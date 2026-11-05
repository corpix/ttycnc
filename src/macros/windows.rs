use std::collections::{BTreeMap, HashSet};

use rhai::{Array, Dynamic, Engine, Map, NativeCallContext};

use super::runtime::{Fail, Request, Shared, num, wait};

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Number(f64),
    Text(String),
    Check(bool),
}

impl Value {
    pub(super) fn dynamic(&self) -> Dynamic {
        match self {
            Self::Number(v) => (*v).into(),
            Self::Text(v) => v.clone().into(),
            Self::Check(v) => (*v).into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Widget {
    Text(String),
    Number {
        id: String,
        label: String,
        value: f64,
        unit: String,
        min: f64,
        max: f64,
        step: f64,
    },
    Choice {
        id: String,
        label: String,
        items: Vec<String>,
        value: String,
    },
    Check {
        id: String,
        label: String,
        value: bool,
    },
    Readout {
        label: String,
        source: String,
    },
    Row,
    Column,
    End,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub id: u64,
    pub title: String,
    pub widgets: Vec<Widget>,
    pub buttons: Vec<String>,
    pub progress: Option<f64>,
    pub live: bool,
}

#[derive(Debug, Clone)]
pub struct Reply {
    pub window: u64,
    pub button: String,
    pub values: BTreeMap<String, Value>,
}

impl Window {
    fn push(&mut self, widget: Widget) -> Result<(), Fail> {
        if self.widgets.len() >= 64 {
            return Err("window supports at most 64 widgets".into());
        }
        self.widgets.push(widget);
        Ok(())
    }

    pub fn values(&self) -> BTreeMap<String, Value> {
        self.widgets
            .iter()
            .filter_map(|w| match w {
                Widget::Number { id, value, .. } => Some((id.clone(), Value::Number(*value))),
                Widget::Choice { id, value, .. } => Some((id.clone(), Value::Text(value.clone()))),
                Widget::Check { id, value, .. } => Some((id.clone(), Value::Check(*value))),
                _ => None,
            })
            .collect()
    }

    pub fn validate_reply(&self, reply: &Reply) -> Result<(), String> {
        if reply.window != self.id || !self.buttons.contains(&reply.button) {
            return Err("unknown window or button".into());
        }
        if reply.values.len() != self.values().len() {
            return Err("missing or extra fields".into());
        }
        for widget in &self.widgets {
            let valid = match widget {
                Widget::Number { id, min, max, .. } => {
                    matches!(reply.values.get(id), Some(Value::Number(v)) if v.is_finite() && v >= min && v <= max)
                }
                Widget::Choice { id, items, .. } => {
                    matches!(reply.values.get(id), Some(Value::Text(v)) if items.contains(v))
                }
                Widget::Check { id, .. } => matches!(reply.values.get(id), Some(Value::Check(_))),
                _ => true,
            };
            if !valid {
                return Err("a field has an invalid value".into());
            }
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), Fail> {
        if self.title.is_empty() || self.title.len() > 120 || self.widgets.len() > 64 {
            return Err("window needs a title of 1..120 bytes and at most 64 widgets".into());
        }
        strings(self.buttons.iter().cloned().map(Dynamic::from).collect())?;
        let mut ids = HashSet::new();
        let mut depth = 0;
        for w in &self.widgets {
            let id = match w {
                Widget::Number {
                    id,
                    value,
                    min,
                    max,
                    step,
                    ..
                } => {
                    if ![value, min, max, step].iter().all(|v| v.is_finite())
                        || min > max
                        || value < min
                        || value > max
                        || *step <= 0.0
                    {
                        return Err(format!(
                            "number '{id}' needs min <= value <= max and a positive step"
                        )
                        .into());
                    }
                    Some(id)
                }
                Widget::Choice {
                    id, items, value, ..
                } => {
                    if !items.contains(value) {
                        return Err(format!("choice '{id}' has an unknown value").into());
                    }
                    Some(id)
                }
                Widget::Check { id, .. } => Some(id),
                Widget::Readout { source, .. } => {
                    if ![
                        "wpos.x",
                        "wpos.y",
                        "wpos.z",
                        "mpos.x",
                        "mpos.y",
                        "mpos.z",
                        "state",
                        "pins.probe",
                        "feed",
                    ]
                    .contains(&source.as_str())
                    {
                        return Err(format!("unknown readout '{source}'").into());
                    }
                    None
                }
                Widget::Row | Widget::Column => {
                    depth += 1;
                    if depth > 4 {
                        return Err("layout is too deeply nested".into());
                    }
                    None
                }
                Widget::End => {
                    if depth == 0 {
                        return Err("end without a row or column".into());
                    }
                    depth -= 1;
                    None
                }
                _ => None,
            };
            if let Some(id) = id
                && (id.is_empty() || id == "button" || !ids.insert(id))
            {
                return Err(format!("invalid or duplicate field '{id}'").into());
            }
        }
        if depth != 0 {
            return Err("row or column needs end()".into());
        }
        Ok(())
    }
}

pub(super) fn reply_map(reply: &Reply) -> Map {
    let mut result: Map = reply
        .values
        .iter()
        .map(|(id, v)| (id.clone().into(), v.dynamic()))
        .collect();
    result.insert("button".into(), reply.button.clone().into());
    result
}

fn strings(items: Array) -> Result<Vec<String>, Fail> {
    if items.is_empty() || items.len() > 16 {
        return Err("provide 1..16 choices or buttons".into());
    }
    let mut seen = HashSet::new();
    items
        .into_iter()
        .map(|v| {
            let s = v.into_string().map_err(|_| "expected text")?;
            if s.is_empty() || s.len() > 120 || !seen.insert(s.clone()) {
                return Err(
                    "choices and buttons need distinct, nonempty labels up to 120 bytes".into(),
                );
            }
            Ok(s)
        })
        .collect()
}

fn present(s: &Shared, w: &mut Window, live: bool) -> Result<(), Fail> {
    w.validate()?;
    w.live = live;
    let mut c = s.borrow_mut();
    if c.in_hook && !live {
        return Err("event hooks cannot wait for windows".into());
    }
    c.window = Some(w.clone());
    c.say(Request::Window(w.clone()));
    Ok(())
}

fn show(s: &Shared, ctx: &NativeCallContext, w: &mut Window) -> Result<Map, Fail> {
    present(s, w, false)?;
    let reply = wait(s, ctx, 3600.0, "window response", |c| c.answer.take())?;
    s.borrow_mut().window = None;
    s.borrow().say(Request::CloseWindow(w.id));
    Ok(reply_map(&reply))
}

pub(super) fn register(engine: &mut Engine, shared: &Shared) {
    engine.register_type_with_name::<Window>("Window");
    let s = shared.clone();
    engine.register_fn("window", move |title: &str| {
        let mut c = s.borrow_mut();
        c.next_window += 1;
        Window {
            id: c.next_window,
            title: title.into(),
            widgets: Vec::new(),
            buttons: vec!["OK".into()],
            progress: None,
            live: false,
        }
    });
    engine.register_fn("text", |w: &mut Window, text: &str| {
        w.push(Widget::Text(text.into()))
    });
    engine.register_fn(
        "number",
        |w: &mut Window, id: &str, label: &str, value: Dynamic, options: Map| -> Result<(), Fail> {
            for key in options.keys() {
                if !["unit", "min", "max", "step"].contains(&key.as_str()) {
                    return Err(format!("unknown number option '{key}'").into());
                }
            }
            let field = |key: &str, default: f64| -> Result<f64, Fail> {
                options.get(key).map(num).unwrap_or(Ok(default))
            };
            let unit = match options.get("unit") {
                Some(v) => v.clone().into_string().map_err(|_| "unit must be text")?,
                None => String::new(),
            };
            w.push(Widget::Number {
                id: id.into(),
                label: label.into(),
                value: num(&value)?,
                unit,
                min: field("min", -1e6)?,
                max: field("max", 1e6)?,
                step: field("step", 1.0)?,
            })?;
            Ok(())
        },
    );
    engine.register_fn(
        "choice",
        |w: &mut Window, id: &str, label: &str, items: Array, value: &str| -> Result<(), Fail> {
            w.push(Widget::Choice {
                id: id.into(),
                label: label.into(),
                items: strings(items)?,
                value: value.into(),
            })?;
            Ok(())
        },
    );
    engine.register_fn(
        "check",
        |w: &mut Window, id: &str, label: &str, value: bool| {
            w.push(Widget::Check {
                id: id.into(),
                label: label.into(),
                value,
            })
        },
    );
    engine.register_fn("readout", |w: &mut Window, label: &str, source: &str| {
        w.push(Widget::Readout {
            label: label.into(),
            source: source.into(),
        })
    });
    engine.register_fn(
        "buttons",
        |w: &mut Window, items: Array| -> Result<(), Fail> {
            w.buttons = strings(items)?;
            Ok(())
        },
    );
    engine.register_fn("row", |w: &mut Window| w.push(Widget::Row));
    engine.register_fn("column", |w: &mut Window| w.push(Widget::Column));
    engine.register_fn("end", |w: &mut Window| w.push(Widget::End));
    let s = shared.clone();
    engine.register_fn(
        "progress",
        move |w: &mut Window, value: Dynamic| -> Result<(), Fail> {
            let v = num(&value)?;
            if !v.is_finite() || !(0.0..=1.0).contains(&v) {
                return Err("progress needs 0..1".into());
            }
            w.progress = Some(v);
            if w.live {
                present(&s, w, true)?;
            }
            Ok(())
        },
    );
    let s = shared.clone();
    engine.register_fn(
        "set",
        move |w: &mut Window, index: i64, text: &str| -> Result<(), Fail> {
            match usize::try_from(index)
                .ok()
                .and_then(|i| w.widgets.get_mut(i))
            {
                Some(Widget::Text(v)) => *v = text.into(),
                _ => return Err("set needs the index of a text widget".into()),
            }
            if w.live {
                present(&s, w, true)?;
            }
            Ok(())
        },
    );
    let s = shared.clone();
    engine.register_fn("show", move |ctx: NativeCallContext, w: &mut Window| {
        show(&s, &ctx, w)
    });
    let s = shared.clone();
    engine.register_fn("open", move |w: &mut Window| present(&s, w, true));
    let s = shared.clone();
    engine.register_fn("close", move |w: &mut Window| {
        let mut c = s.borrow_mut();
        if c.window.as_ref().is_some_and(|active| active.id == w.id) {
            c.window = None;
            c.say(Request::CloseWindow(w.id));
        }
        w.live = false;
    });
    let s = shared.clone();
    engine.register_fn(
        "ask",
        move |ctx: NativeCallContext, text: &str, buttons: Array| -> Result<String, Fail> {
            let id = {
                let mut c = s.borrow_mut();
                c.next_window += 1;
                c.next_window
            };
            let mut w = Window {
                id,
                title: "Question".into(),
                widgets: vec![Widget::Text(text.into())],
                buttons: strings(buttons)?,
                progress: None,
                live: false,
            };
            Ok(show(&s, &ctx, &mut w)?.get("button").unwrap().to_string())
        },
    );
    let s = shared.clone();
    engine.register_fn("ask", move |ctx: NativeCallContext, w: &mut Window| {
        show(&s, &ctx, w)
    });
}
