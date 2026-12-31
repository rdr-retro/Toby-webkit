//! Marcadores: una línea por página, dirección y nombre separados por un tabulador.
use std::path::PathBuf;

#[derive(Default)]
pub struct Marks {
    pub list: Vec<(String, String)>,
    /// Sin fichero (en las pruebas) solo viven en memoria.
    file: Option<PathBuf>,
}

fn place() -> Option<PathBuf> {
    // Las pruebas no miran los de nadie.
    if cfg!(test) { return None }
    #[cfg(feature = "embed")]
    if let Some(d) = crate::phone::place() { return Some(d.join("toby-nav").join("marcadores.txt")) }
    let dir = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) { dir("APPDATA") } else { dir("XDG_CONFIG_HOME").or_else(|| dir("HOME").map(|h| h.join(".config"))) };
    Some(base?.join("toby-nav").join("marcadores.txt"))
}

/// El nombre elegido en Ajustes: si existe el fichero, solo el propio.
fn name_file() -> Option<PathBuf> { Some(place()?.with_file_name("nombre-propio")) }
pub fn own_name_kept() -> bool { name_file().is_some_and(|f| f.exists()) }
pub fn keep_own_name(on: bool) {
    let Some(f) = name_file() else { return };
    if !on { let _ = std::fs::remove_file(f); return }
    if let Some(d) = f.parent() { let _ = std::fs::create_dir_all(d); }
    let _ = std::fs::write(f, "si\n");
}

fn read(text: &str) -> Vec<(String, String)> {
    text.lines().filter_map(|l| l.split_once('\t')).map(|(u, n)| (u.to_owned(), n.to_owned())).collect()
}

impl Marks {
    pub fn load() -> Self {
        let file = place();
        let list = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| read(&t)).unwrap_or_default();
        Self { list, file }
    }

    pub fn has(&self, url: &str) -> bool { self.list.iter().any(|m| m.0 == url) }

    /// Guarda la página, o la quita si ya estaba.
    pub fn toggle(&mut self, url: &str, name: &str) {
        if self.has(url) { self.list.retain(|m| m.0 != url) } else {
            let name: String = name.chars().map(|c| if c.is_control() { ' ' } else { c }).take(200).collect();
            self.list.push((url.to_owned(), name));
            self.list.sort_by_key(|m| m.1.to_lowercase());
        }
        self.save();
    }

    pub fn remove(&mut self, i: usize) {
        if i < self.list.len() {
            self.list.remove(i);
            self.save();
        }
    }

    fn save(&self) {
        let Some(file) = &self.file else { return };
        let text: String = self.list.iter().map(|(u, n)| format!("{u}\t{n}\n")).collect();
        // Primero aparte: si se corta a medias, los de antes siguen ahí.
        let temp = file.with_extension("nuevo");
        let done = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&temp, text)).and_then(|_| std::fs::rename(&temp, file));
        if let Err(e) = done { eprintln!("No se pueden guardar los marcadores: {e}") }
    }
}

#[test]
fn bookmarks_survive_a_restart() {
    let file = std::env::temp_dir().join(format!("toby-marcas-{}", std::process::id())).join("m.txt");
    let mut m = Marks { list: vec![], file: Some(file.clone()) };
    m.toggle("https://b.org/", "Zorro");
    m.toggle("https://a.org/", "árbol\tcon\nsalto");
    let again = read(&std::fs::read_to_string(&file).unwrap());
    assert_eq!(again, m.list);
    assert_eq!(again.len(), 2);
    m.toggle("https://b.org/", "");
    assert!(!m.has("https://b.org/") && m.has("https://a.org/"));
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}
