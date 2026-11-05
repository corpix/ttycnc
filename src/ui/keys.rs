use egui::{Key, Modifiers};

use super::view::Projection;
use crate::dialect::Realtime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Jog,
    Files,
    Macros,
    Run,
    View,
    Device,
}

impl Screen {
    pub const ALL: [Screen; 6] = [
        Screen::Jog,
        Screen::Files,
        Screen::Macros,
        Screen::Run,
        Screen::View,
        Screen::Device,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Jog => "Jog",
            Self::Files => "Files",
            Self::Macros => "Macros",
            Self::Run => "Run",
            Self::View => "View",
            Self::Device => "Device",
        }
    }

    pub fn next(self, step: isize) -> Self {
        let i = Self::ALL.iter().position(|s| *s == self).unwrap_or(0) as isize;
        Self::ALL[(i + step).rem_euclid(Self::ALL.len() as isize) as usize]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Screen(Screen),
    RefreshMacros,
    BuiltinMacros,
    UserMacros,
    NextScreen,
    PrevScreen,
    JogStep { axis: usize, sign: f64 },
    JogHold { axis: usize, sign: f64 },
    JogRelease,
    Step(usize),
    ZeroAll,
    Zero(usize),
    GoToZero,
    Home,
    Unlock,
    Reset,
    CheckMode,
    HoldResume,
    Stop,
    Start,
    Override(Realtime),
    OverridesReset,
    ToggleSpindle,
    Up,
    Down,
    PageUp,
    PageDown,
    Enter,
    Back,
    Connect,
    Disconnect,
    Confirm,
    Cancel,
    ZoomIn,
    ZoomOut,
    ZoomFit,
    Projection(Projection),
    NextProjection,
    Pan { right: i8, up: i8 },
    CenterOnTool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Context {
    Screen(Screen),
    Dialog,
    Editing,
}

fn jog_axis(key: Key) -> Option<(usize, f64)> {
    Some(match key {
        Key::ArrowLeft => (0, -1.0),
        Key::ArrowRight => (0, 1.0),
        Key::ArrowUp => (1, 1.0),
        Key::ArrowDown => (1, -1.0),
        Key::PageUp | Key::Equals | Key::Plus => (2, 1.0),
        Key::PageDown | Key::Minus => (2, -1.0),
        _ => return None,
    })
}

fn jog(key: Key, modifiers: Modifiers, repeat: bool) -> Option<Option<Action>> {
    let (axis, sign) = jog_axis(key)?;
    if repeat {
        return Some(None);
    }
    Some(Some(if modifiers.shift {
        Action::JogHold { axis, sign }
    } else {
        Action::JogStep { axis, sign }
    }))
}

fn digit(key: Key) -> Option<usize> {
    Some(match key {
        Key::Num0 => 0,
        Key::Num1 => 1,
        Key::Num2 => 2,
        Key::Num3 => 3,
        Key::Num4 => 4,
        Key::Num5 => 5,
        Key::Num6 => 6,
        Key::Num7 => 7,
        Key::Num8 => 8,
        Key::Num9 => 9,
        _ => return None,
    })
}

pub fn map(
    context: Context,
    key: Key,
    modifiers: Modifiers,
    pressed: bool,
    repeat: bool,
) -> Option<Action> {
    if !pressed {
        return match (context, jog_axis(key)) {
            (Context::Screen(Screen::Jog | Screen::View), Some(_)) => Some(Action::JogRelease),
            _ => None,
        };
    }
    match context {
        Context::Dialog => {
            return match key {
                Key::Enter => Some(Action::Confirm),
                Key::Escape => Some(Action::Cancel),
                Key::Space if !repeat => Some(Action::HoldResume),
                Key::U => Some(Action::Unlock),
                Key::H => Some(Action::Home),
                Key::R => Some(Action::Reset),
                _ => None,
            };
        }
        Context::Editing => {
            return match key {
                Key::Escape => Some(Action::Cancel),
                Key::Tab if modifiers.shift => Some(Action::PrevScreen),
                Key::Tab => Some(Action::NextScreen),
                _ => None,
            };
        }
        Context::Screen(_) => {}
    }
    let Context::Screen(screen) = context else {
        return None;
    };
    match key {
        Key::Tab if modifiers.shift => return Some(Action::PrevScreen),
        Key::Tab => return Some(Action::NextScreen),
        Key::Space if !repeat => return Some(Action::HoldResume),
        Key::Escape => return Some(Action::Stop),
        _ => {}
    }
    match screen {
        Screen::Jog => {
            if let Some(action) = jog(key, modifiers, repeat) {
                return action;
            }
            if let Some(d) = digit(key) {
                return Some(if d == 0 {
                    Action::ZeroAll
                } else {
                    Action::Step(d - 1)
                });
            }
            match key {
                Key::X => Some(Action::Zero(0)),
                Key::Y => Some(Action::Zero(1)),
                Key::Z => Some(Action::Zero(2)),
                Key::G => Some(Action::GoToZero),
                Key::H => Some(Action::Home),
                Key::U => Some(Action::Unlock),
                Key::R => Some(Action::Reset),
                Key::K => Some(Action::CheckMode),
                _ => None,
            }
        }
        Screen::Macros => match key {
            Key::B => Some(Action::BuiltinMacros),
            Key::U => Some(Action::UserMacros),
            Key::ArrowUp => Some(Action::Up),
            Key::ArrowDown => Some(Action::Down),
            Key::PageUp => Some(Action::PageUp),
            Key::PageDown => Some(Action::PageDown),
            Key::Enter => Some(Action::Enter),
            Key::F5 => Some(Action::RefreshMacros),
            _ => None,
        },
        Screen::Files => match key {
            Key::ArrowUp => Some(Action::Up),
            Key::ArrowDown => Some(Action::Down),
            Key::PageUp => Some(Action::PageUp),
            Key::PageDown => Some(Action::PageDown),
            Key::Enter => Some(Action::Enter),
            Key::Backspace | Key::ArrowLeft => Some(Action::Back),
            _ => None,
        },
        Screen::Run => match key {
            Key::P if !repeat => Some(Action::ToggleSpindle),
            Key::Enter | Key::S => Some(Action::Start),
            Key::OpenBracket => Some(Action::Override(Realtime::FeedMinus10)),
            Key::CloseBracket => Some(Action::Override(Realtime::FeedPlus10)),
            Key::Semicolon => Some(Action::Override(Realtime::SpindleMinus10)),
            Key::Quote => Some(Action::Override(Realtime::SpindlePlus10)),
            Key::Num1 => Some(Action::Override(Realtime::Rapid25)),
            Key::Num2 => Some(Action::Override(Realtime::Rapid50)),
            Key::Num3 => Some(Action::Override(Realtime::RapidReset)),
            Key::Backslash => Some(Action::OverridesReset),
            _ => None,
        },
        Screen::View => {
            if let Some(action) = jog(key, modifiers, repeat) {
                return action;
            }
            match (key, digit(key)) {
                (_, Some(d)) if d > 0 => Some(Action::Step(d - 1)),
                (Key::CloseBracket, _) => Some(Action::ZoomIn),
                (Key::OpenBracket, _) => Some(Action::ZoomOut),
                (Key::Backslash, _) => Some(Action::ZoomFit),
                (Key::T, _) => Some(Action::Projection(Projection::Top)),
                (Key::B, _) => Some(Action::Projection(Projection::Bottom)),
                (Key::L, _) => Some(Action::Projection(Projection::Left)),
                (Key::R, _) => Some(Action::Projection(Projection::Right)),
                (Key::I, _) => Some(Action::Projection(Projection::Iso)),
                (Key::V, _) => Some(Action::NextProjection),
                (Key::W, _) => Some(Action::Pan { right: 0, up: 1 }),
                (Key::S, _) => Some(Action::Pan { right: 0, up: -1 }),
                (Key::A, _) => Some(Action::Pan { right: -1, up: 0 }),
                (Key::D, _) => Some(Action::Pan { right: 1, up: 0 }),
                (Key::C, _) => Some(Action::CenterOnTool),
                _ => None,
            }
        }
        Screen::Device => match key {
            Key::ArrowUp => Some(Action::Up),
            Key::ArrowDown => Some(Action::Down),
            Key::Enter => Some(Action::Connect),
            Key::D => Some(Action::Disconnect),
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers::NONE;
    const SHIFT: Modifiers = Modifiers::SHIFT;
    const JOG: Context = Context::Screen(Screen::Jog);

    #[test]
    fn jog_keys() {
        assert_eq!(
            map(JOG, Key::ArrowRight, NONE, true, false),
            Some(Action::JogStep { axis: 0, sign: 1.0 })
        );
        assert_eq!(
            map(JOG, Key::PageDown, NONE, true, false),
            Some(Action::JogStep {
                axis: 2,
                sign: -1.0
            })
        );
        assert_eq!(map(JOG, Key::ArrowRight, NONE, true, true), None);
        assert_eq!(
            map(JOG, Key::ArrowUp, SHIFT, true, false),
            Some(Action::JogHold { axis: 1, sign: 1.0 })
        );
        assert_eq!(
            map(JOG, Key::ArrowUp, SHIFT, false, false),
            Some(Action::JogRelease)
        );
        assert_eq!(
            map(JOG, Key::Num3, NONE, true, false),
            Some(Action::Step(2))
        );
        assert_eq!(
            map(JOG, Key::Num0, NONE, true, false),
            Some(Action::ZeroAll)
        );
        assert_eq!(map(JOG, Key::Z, NONE, true, false), Some(Action::Zero(2)));
    }

    #[test]
    fn global_keys_everywhere_but_dialogs() {
        for screen in Screen::ALL {
            let c = Context::Screen(screen);
            assert_eq!(
                map(c, Key::Space, NONE, true, false),
                Some(Action::HoldResume)
            );
            assert_eq!(map(c, Key::Escape, NONE, true, false), Some(Action::Stop));
            assert_eq!(
                map(c, Key::Tab, NONE, true, false),
                Some(Action::NextScreen)
            );
            assert_eq!(
                map(c, Key::Tab, SHIFT, true, false),
                Some(Action::PrevScreen)
            );
        }
        assert_eq!(
            map(Context::Dialog, Key::Escape, NONE, true, false),
            Some(Action::Cancel)
        );
        assert_eq!(
            map(Context::Dialog, Key::Enter, NONE, true, false),
            Some(Action::Confirm)
        );
        assert_eq!(map(Context::Editing, Key::H, NONE, true, false), None);
        assert_eq!(
            map(Context::Editing, Key::Escape, NONE, true, false),
            Some(Action::Cancel)
        );
    }

    #[test]
    fn run_and_files_keys() {
        let run = Context::Screen(Screen::Run);
        assert_eq!(
            map(run, Key::P, NONE, true, false),
            Some(Action::ToggleSpindle)
        );
        assert_eq!(map(run, Key::P, NONE, true, true), None);
        assert_eq!(map(run, Key::Enter, NONE, true, false), Some(Action::Start));
        assert_eq!(
            map(run, Key::CloseBracket, NONE, true, false),
            Some(Action::Override(Realtime::FeedPlus10))
        );
        let files = Context::Screen(Screen::Files);
        assert_eq!(
            map(files, Key::Backspace, NONE, true, false),
            Some(Action::Back)
        );
        assert_eq!(map(files, Key::H, NONE, true, false), None);
    }

    #[test]
    fn view_jogs_and_zooms() {
        let view = Context::Screen(Screen::View);
        assert_eq!(
            map(view, Key::ArrowLeft, NONE, true, false),
            Some(Action::JogStep {
                axis: 0,
                sign: -1.0
            })
        );
        assert_eq!(
            map(view, Key::PageUp, SHIFT, true, false),
            Some(Action::JogHold { axis: 2, sign: 1.0 })
        );
        assert_eq!(
            map(view, Key::PageUp, SHIFT, false, false),
            Some(Action::JogRelease)
        );
        assert_eq!(
            map(view, Key::Num2, NONE, true, false),
            Some(Action::Step(1))
        );
        assert_eq!(map(view, Key::Num0, NONE, true, false), None);
        assert_eq!(map(view, Key::H, NONE, true, false), None);
        assert_eq!(
            map(view, Key::CloseBracket, NONE, true, false),
            Some(Action::ZoomIn)
        );
        assert_eq!(
            map(view, Key::OpenBracket, NONE, true, false),
            Some(Action::ZoomOut)
        );
        assert_eq!(
            map(view, Key::Backslash, NONE, true, false),
            Some(Action::ZoomFit)
        );
    }

    #[test]
    fn view_picks_projections() {
        let view = Context::Screen(Screen::View);
        assert_eq!(
            map(view, Key::R, NONE, true, false),
            Some(Action::Projection(Projection::Right))
        );
        assert_eq!(
            map(view, Key::V, NONE, true, false),
            Some(Action::NextProjection)
        );
        assert_eq!(
            map(Context::Screen(Screen::Jog), Key::R, NONE, true, false),
            Some(Action::Reset)
        );
    }

    #[test]
    fn view_pans() {
        let view = Context::Screen(Screen::View);
        assert_eq!(
            map(view, Key::A, NONE, true, false),
            Some(Action::Pan { right: -1, up: 0 })
        );
        assert_eq!(
            map(view, Key::W, NONE, true, true),
            Some(Action::Pan { right: 0, up: 1 })
        );
        assert_eq!(
            map(view, Key::C, NONE, true, false),
            Some(Action::CenterOnTool)
        );
    }

    #[test]
    fn screens_cycle() {
        assert_eq!(Screen::Jog.next(1), Screen::Files);
        assert_eq!(Screen::Jog.next(-1), Screen::Device);
        assert_eq!(Screen::Device.next(1), Screen::Jog);
        assert_eq!(Screen::Run.next(1), Screen::View);
    }
}
