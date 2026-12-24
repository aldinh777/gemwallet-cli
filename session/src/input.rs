use bitflags::bitflags;

bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Modifiers: u8 {
        const NONE = 0;
        const SHIFT = 1;
        const CONTROL = 2;
        const ALT = 4;
        const OTHER = 8;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Submit,
    Back,
    Erase,
    NextField,
    PreviousField,
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    First,
    Last,
    Character(char),
    Function(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Input {
    pub command: Command,
    pub modifiers: Modifiers,
}

impl Input {
    pub fn new(command: Command, modifiers: Modifiers) -> Self {
        Self { command, modifiers }
    }
}

impl From<Command> for Input {
    fn from(command: Command) -> Self {
        Self::new(command, Modifiers::NONE)
    }
}
