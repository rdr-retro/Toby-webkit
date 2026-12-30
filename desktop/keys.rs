//! Teclas, las mismas en el sistema sea.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    Escape,
    Space,
    Backspace,
    Delete,
    Tab,
    Return,
    F5,
    Char(char),
}
