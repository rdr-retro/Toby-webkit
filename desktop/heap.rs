//! Reparto de memoria propio para trozos pequeños.
//!
//! Una página pide y suelta millones de trozos de pocos bytes. Aquí cada hilo
//! guarda los que suelta, por tamaños, y los vuelve a dar sin preguntar a nadie.
//! Los grandes van al sistema. Lo que un hilo acumula de más pasa a un fondo
//! común, para que no se quede con lo que otro va a necesitar.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::UnsafeCell;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};

const STEP: usize = 16;
const MOST: usize = 1024;
const KINDS: usize = MOST / STEP;
/// De cuánto en cuánto se pide al sistema.
const CHUNK: usize = 1 << 18;
/// Lo que puede guardar un hilo de cada tamaño, en bytes.
const KEEP: usize = 1 << 20;

/// Un trozo libre: dónde está el siguiente. El primero de una tanda dice además
/// dónde empieza la tanda que sigue en el fondo.
struct Free { next: *mut Free, batch: *mut Free }

struct Shelf { list: [*mut Free; KINDS], count: [u32; KINDS], at: usize, end: usize }
struct Mine(UnsafeCell<Shelf>);

struct Common { busy: AtomicBool, list: UnsafeCell<[*mut Free; KINDS]>, spare: UnsafeCell<[(usize, usize); 64]> }
// Solo se toca con `busy` cogido.
unsafe impl Sync for Common {}
static COMMON: Common = Common { busy: AtomicBool::new(false), list: UnsafeCell::new([null_mut(); KINDS]), spare: UnsafeCell::new([(0, 0); 64]) };

impl Common {
    fn with<T>(&self, f: impl FnOnce(&mut [*mut Free; KINDS], &mut [(usize, usize); 64]) -> T) -> T {
        while self.busy.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() { while self.busy.load(Ordering::Relaxed) { std::hint::spin_loop() } }
        // Seguro: `busy` deja pasar a uno solo.
        let r = unsafe { f(&mut *self.list.get(), &mut *self.spare.get()) };
        self.busy.store(false, Ordering::Release);
        r
    }
}

thread_local! { static MINE: Mine = const { Mine(UnsafeCell::new(Shelf { list: [null_mut(); KINDS], count: [0; KINDS], at: 0, end: 0 })) }; }

impl Drop for Mine {
    /// El hilo se acaba: todo lo suyo, al fondo.
    fn drop(&mut self) {
        let s = self.0.get_mut();
        COMMON.with(|list, spare| {
            for (mine, common) in s.list.iter_mut().zip(list) {
                if mine.is_null() { continue }
                unsafe { (**mine).batch = *common }
                *common = std::mem::replace(mine, null_mut());
            }
            if s.end > s.at { if let Some(p) = spare.iter_mut().find(|p| p.1 == 0) { *p = (s.at, s.end) } }
            (s.at, s.end) = (0, 0);
        });
    }
}

impl Shelf {
    #[inline]
    unsafe fn take(&mut self, k: usize) -> *mut u8 {
        let p = self.list[k];
        if p.is_null() { return self.fresh(k) }
        self.list[k] = (*p).next;
        self.count[k] = self.count[k].wrapping_sub(1);
        p.cast()
    }
    #[inline]
    unsafe fn give(&mut self, k: usize, p: *mut u8) {
        let p: *mut Free = p.cast();
        (*p).next = self.list[k];
        self.list[k] = p;
        self.count[k] = self.count[k].wrapping_add(1);
        if self.count[k] as usize * (k + 1) * STEP > KEEP { self.share(k) }
    }
    /// No queda ninguno: una tanda del fondo, o un trozo sin estrenar.
    #[cold]
    unsafe fn fresh(&mut self, k: usize) -> *mut u8 {
        let batch = COMMON.with(|list, _| { let b = list[k]; if !b.is_null() { list[k] = (*b).batch } b });
        if !batch.is_null() {
            // Cuántos trae no se sabe; se cuentan según se sueltan.
            self.list[k] = (*batch).next;
            self.count[k] = 0;
            return batch.cast();
        }
        let size = (k + 1) * STEP;
        if self.end - self.at < size {
            let spare = COMMON.with(|_, spare| spare.iter_mut().find(|p| p.1 - p.0 >= size).map(std::mem::take));
            let (at, end) = match spare {
                Some(s) => s,
                None => { let p = System.alloc(Layout::from_size_align_unchecked(CHUNK, STEP)) as usize; if p == 0 { return null_mut() } (p, p + CHUNK) }
            };
            // Lo que sobraba se aprovecha como trozo suelto.
            let left = (self.end - self.at) / STEP;
            if left > 0 { let old = self.at as *mut u8; self.give(left.min(KINDS) - 1, old) }
            (self.at, self.end) = (at, end);
        }
        let p = self.at;
        self.at += size;
        p as *mut u8
    }
    /// Demasiados guardados: al fondo, todos menos lo que se acaba de soltar.
    #[cold]
    unsafe fn share(&mut self, k: usize) {
        let b = self.list[k];
        self.list[k] = null_mut();
        self.count[k] = 0;
        COMMON.with(|list, _| { (*b).batch = list[k]; list[k] = b });
    }
}

pub struct Own;
#[inline]
fn kind(l: Layout) -> Option<usize> { if l.size() <= MOST && l.align() <= STEP && l.size() > 0 { Some((l.size() - 1) / STEP) } else { None } }

// Seguro: cada trozo es de un solo dueño, mide al menos lo pedido y está
// alineado a 16; el tamaño que llega al soltarlo es el mismo con que se pidió.
unsafe impl GlobalAlloc for Own {
    #[inline]
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let Some(k) = kind(l) else { return System.alloc(l) };
        // Un hilo que ya se ha despedido usa un estante de paso.
        MINE.try_with(|m| (*m.0.get()).take(k)).unwrap_or_else(|_| { let mut s = Mine(UnsafeCell::new(Shelf { list: [null_mut(); KINDS], count: [0; KINDS], at: 0, end: 0 })); s.0.get_mut().take(k) })
    }
    #[inline]
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        let Some(k) = kind(l) else { return System.dealloc(p, l) };
        if MINE.try_with(|m| (*m.0.get()).give(k, p)).is_err() { let mut s = Mine(UnsafeCell::new(Shelf { list: [null_mut(); KINDS], count: [0; KINDS], at: 0, end: 0 })); s.0.get_mut().give(k, p) }
    }
    #[inline]
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        let new = Layout::from_size_align_unchecked(size, l.align());
        match (kind(l), kind(new)) {
            (None, None) => return System.realloc(p, l, size),
            (Some(a), Some(b)) if a == b => return p,
            _ => {}
        }
        let q = self.alloc(new);
        if !q.is_null() { std::ptr::copy_nonoverlapping(p, q, l.size().min(size)); self.dealloc(p, l) }
        q
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn small_pieces_come_and_go_between_threads() {
        let (tx, rx) = std::sync::mpsc::channel::<Vec<Vec<u8>>>();
        let end = std::thread::spawn(move || { let mut n = 0usize; for l in rx { for v in &l { assert!(v.iter().all(|b| *b == v.len() as u8), "nadie pisa lo de otro"); n += 1 } } n });
        let makers: Vec<_> = (0..4).map(|t| { let tx = tx.clone(); std::thread::spawn(move || for r in 0..40 { let list = (0..2000usize).map(|i| { let n = 1 + (i * 7 + r + t) % 1100; let mut v = Vec::new(); for _ in 0..n.min(255) { v.push(0u8) } let n = v.len() as u8; v.fill(n); v }).collect(); let _ = tx.send(list); }) }).collect();
        drop(tx);
        for m in makers { m.join().unwrap() }
        assert_eq!(end.join().unwrap(), 4 * 40 * 2000);
    }
}
