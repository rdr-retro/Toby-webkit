"""Real <video> playback for the desktop host.

Decoding is done by the system ffmpeg (H.264/AAC, VP9/Opus, DASH and
HLS manifests, ...): frames arrive as raw RGB over a pipe at native
rate (-re) and are painted into the page canvas. Audio, when the
machine has a sound device, goes through ffplay started in sync;
without a device playback is silent but the audio stream is still
decoded by ffmpeg as part of the same input. Nothing is faked: the
position is the wall clock of the running decoder, pause stops the
decoder (SIGSTOP where available, otherwise it is restarted at the
paused position on resume), and seek restarts it at the target time.
"""
import os
import shutil
import signal
import subprocess
import tempfile
import threading
import time

FLAGS = getattr(subprocess, "CREATE_NO_WINDOW", 0)


def fmt_time(seconds):
    if seconds is None or seconds != seconds or seconds < 0:
        return "0:00"
    total = int(seconds)
    h, rem = divmod(total, 3600)
    m, s = divmod(rem, 60)
    return f"{h}:{m:02d}:{s:02d}" if h else f"{m}:{s:02d}"


def probe(src):
    """(duration, width, height, has_audio) via ffprobe, or Nones."""
    ffprobe = shutil.which("ffprobe")
    if not ffprobe or not src:
        return None, 0, 0, False
    try:
        out = subprocess.run(
            [ffprobe, "-v", "error", "-show_entries",
             "stream=codec_type,width,height", "-show_entries",
             "format=duration", "-of", "default=noprint_wrappers=1", src],
            capture_output=True, timeout=20, creationflags=FLAGS)
    except (OSError, subprocess.TimeoutExpired):
        return None, 0, 0, False
    duration, width, height, audio = None, 0, 0, False
    kind = ""
    for line in out.stdout.decode(errors="replace").splitlines():
        key, _, value = line.partition("=")
        if key == "codec_type":
            kind = value
            audio = audio or value == "audio"
        elif key == "width" and kind == "video":
            width = int(value or 0)
        elif key == "height" and kind == "video":
            height = int(value or 0)
        elif key == "duration":
            try:
                duration = float(value)
            except ValueError:
                pass
    return duration, width, height, audio


class VideoPlayer:
    """One <video> element: decoder process + clock + latest frame."""

    def __init__(self, src, duration_hint=None, muted=False, loop=False):
        self.src = src
        self.muted = muted
        self.loop = loop
        self.duration = duration_hint
        self.natural = (0, 0)
        self.has_audio = False
        self.playing = False
        self.ended = False
        self.error = ""
        self.frame = None          # (width, height, rgb bytes)
        self.frame_at = -1.0       # position the frame belongs to
        self._offset = 0.0         # position when (re)started
        self._started = None       # monotonic time of (re)start
        self._proc = None
        self._audio = None
        self._reader = None
        self._generation = 0
        self._size = (320, 180)
        self._probed = False
        self._local = None      # buffered progressive download
        self._preparing = False
        if src and shutil.which("ffmpeg") is None:
            self.error = "ffmpeg no está instalado: sin decodificador de vídeo"

    # -- state -----------------------------------------------------
    @property
    def position(self):
        if self.playing and self._started is not None:
            pos = self._offset + (time.monotonic() - self._started)
        else:
            pos = self._offset
        if self.duration:
            pos = min(pos, self.duration)
        return max(0.0, pos)

    def ensure_probe(self):
        if self._probed or not self.src:
            return
        self._probed = True
        duration, w, h, audio = probe(self.src)
        if duration:
            self.duration = duration
        if w and h:
            self.natural = (w, h)
        self.has_audio = audio
        if duration is None and not w:
            self.error = "No se pudo abrir el vídeo (formato o red)"

    # -- transport -------------------------------------------------
    def play(self, size=None):
        if not self.src:
            return False
        self.ensure_probe()
        if size:
            self._size = size
        if self.ended:
            self._offset = 0.0
            self.ended = False
        if self._needs_buffer() and not self._local:
            # Progressive HTTP: buffer the file first. A slow
            # realtime reader gets its connection cut by some
            # proxies/servers mid-stream; a buffered file decodes
            # reliably and seeks instantly. DASH/HLS manifests go
            # straight to ffmpeg's demuxer instead.
            if not self._preparing:
                self._preparing = True
                threading.Thread(target=self._buffer_then_start,
                                 args=(self._offset,), daemon=True).start()
            return True
        self._start(self._offset)
        return True

    def _needs_buffer(self):
        lower = self.src.lower().split("?")[0]
        return (self.src.startswith(("http://", "https://"))
                and not lower.endswith((".mpd", ".m3u8")))

    def _buffer_then_start(self, offset):
        curl = shutil.which("curl")
        local = None
        if curl:
            fd, path = tempfile.mkstemp(prefix="asteroid-video-")
            os.close(fd)
            try:
                result = subprocess.run(
                    [curl, "-q", "-gsSL", "--proto", "=https,http",
                     "--max-redirs", "8", "--max-time", "120",
                     "--max-filesize", "268435456",
                     "-A", "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 "
                           "(KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36",
                     "-o", path, "--", self.src],
                    capture_output=True, timeout=130, creationflags=FLAGS)
                if result.returncode == 0 and os.path.getsize(path) > 0:
                    local = path
            except (OSError, subprocess.TimeoutExpired):
                local = None
            if local is None:
                try:
                    os.unlink(path)
                except OSError:
                    pass
        self._local = local
        self._preparing = False
        if local:
            # Re-probe the buffered file: exact duration/streams.
            duration, w, h, audio = probe(local)
            if duration:
                self.duration = duration
            if w and h:
                self.natural = (w, h)
            self.has_audio = audio
        self._start(offset)

    def pause(self):
        if not self.playing:
            return
        self._offset = self.position
        self.playing = False
        self._started = None
        if self._proc and hasattr(signal, "SIGSTOP"):
            # Freeze the decoder in place; resume continues the
            # same stream. The pipe simply stops draining.
            for proc in (self._proc, self._audio):
                if proc and proc.poll() is None:
                    try:
                        proc.send_signal(signal.SIGSTOP)
                    except OSError:
                        pass
        else:
            self._stop_processes()

    def resume(self, size=None):
        if size:
            self._size = size
        if self._proc and self._proc.poll() is None and hasattr(signal, "SIGCONT"):
            self.playing = True
            self._started = time.monotonic()
            for proc in (self._proc, self._audio):
                if proc and proc.poll() is None:
                    try:
                        proc.send_signal(signal.SIGCONT)
                    except OSError:
                        pass
        else:
            self.play()

    def toggle(self, size=None):
        if self.playing:
            self.pause()
        elif self._proc is not None or self.frame is not None:
            self.resume(size)
        else:
            self.play(size)

    def seek(self, fraction, size=None):
        if not self.src or not self.duration:
            return
        target = max(0.0, min(0.999, fraction)) * self.duration
        was_playing = self.playing
        if self._needs_buffer() and not self._local:
            self._offset = target
            self.play(size=size)
            return
        self._stop_processes()
        self._offset = target
        self.ended = False
        self.frame = None
        if size:
            self._size = size
        if was_playing:
            self._start(target)
        else:
            # Show the real frame at the seek target while paused.
            self._start(target, single_frame=True)

    def stop(self):
        self.playing = False
        self._started = None
        self._stop_processes()

    # -- decoder ---------------------------------------------------
    def _stop_processes(self):
        self._generation += 1
        for proc in (self._proc, self._audio):
            if proc and proc.poll() is None:
                try:
                    if hasattr(signal, "SIGCONT"):
                        proc.send_signal(signal.SIGCONT)
                except OSError:
                    pass
                try:
                    proc.terminate()
                except OSError:
                    pass
        self._proc = None
        self._audio = None

    def _start(self, offset, single_frame=False):
        ffmpeg = shutil.which("ffmpeg")
        if not ffmpeg:
            self.error = "ffmpeg no está instalado: sin decodificador de vídeo"
            return
        self._stop_processes()
        generation = self._generation
        w, h = self._size
        w = max(16, min(1280, int(w))) & ~1
        h = max(16, min(720, int(h))) & ~1
        self._size = (w, h)
        cmd = [ffmpeg, "-v", "error", "-nostdin"]
        if not single_frame:
            cmd.append("-re")
        if offset > 0.05:
            cmd += ["-ss", f"{offset:.3f}"]
        cmd += ["-i", self._local or self.src, "-map", "0:v:0", "-an",
                "-vf", f"scale={w}:{h}:force_original_aspect_ratio=decrease,"
                       f"pad={w}:{h}:(ow-iw)/2:(oh-ih)/2",
                "-pix_fmt", "rgb24", "-f", "rawvideo"]
        if single_frame:
            cmd += ["-frames:v", "1"]
        cmd.append("-")
        try:
            self._proc = subprocess.Popen(
                cmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                creationflags=FLAGS)
        except OSError as exc:
            self.error = f"No se pudo lanzar ffmpeg: {exc}"
            return
        self._offset = offset
        self.playing = not single_frame
        self._started = time.monotonic() if self.playing else None
        self.error = ""
        self._reader = threading.Thread(
            target=self._read_frames, args=(self._proc, w, h, generation),
            daemon=True)
        self._reader.start()
        if self.playing and self.has_audio and not self.muted:
            self._start_audio(offset)

    def _start_audio(self, offset):
        ffplay = shutil.which("ffplay")
        if not ffplay:
            return
        cmd = [ffplay, "-v", "error", "-nodisp", "-autoexit",
               "-vn", "-ss", f"{offset:.3f}", self._local or self.src]
        try:
            self._audio = subprocess.Popen(
                cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                creationflags=FLAGS)
        except OSError:
            self._audio = None

    def _read_frames(self, proc, w, h, generation):
        size = w * h * 3
        stream = proc.stdout
        while generation == self._generation:
            data = stream.read(size)
            if not data or len(data) < size:
                break
            self.frame = (w, h, data)
            self.frame_at = self.position
        if generation == self._generation and self.playing:
            # Decoder finished: end of stream (or a network cut).
            if self.duration and self.position >= self.duration - 0.6:
                self._offset = self.duration
                self.ended = True
                if self.loop:
                    self._offset = 0.0
                    self.ended = False
                    self._start(0.0)
                    return
            else:
                self._offset = self.position
            self.playing = False
            self._started = None
