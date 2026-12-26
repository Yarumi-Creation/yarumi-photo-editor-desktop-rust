//! Questions to the user. A dialog is a list of controls plus what to do with the answers.

use crate::params::{self as p, Param, Values};
use crate::state::App;
use slint::Image;
use std::rc::Rc;
use yarumi_ui::DialogInfo;

type OnOk = Rc<dyn Fn(&mut App, &Values) -> Result<(), String>>;
type OnChange = Rc<dyn Fn(&mut App, &str, &Values) -> Option<Vec<Param>>>;
type Plain = Rc<dyn Fn(&mut App)>;

#[derive(Clone)]
pub struct Dialog {
    pub title: String,
    pub ok: String,
    pub other: String,
    pub cancel: String,
    pub danger: bool,
    pub width: f32,
    pub params: Vec<Param>,
    pub image: Image,
    pub error: String,
    pub on_ok: OnOk,
    /// Called after a control changed; may return new controls.
    pub on_change: Option<OnChange>,
    pub on_other: Option<Plain>,
    pub on_cancel: Option<Plain>,
    /// Shown again when this one closes (a colour picker over another question).
    pub under: Option<Box<Dialog>>,
}

impl Dialog {
    pub fn new(
        title: &str,
        ok: &str,
        params: Vec<Param>,
        on_ok: impl Fn(&mut App, &Values) -> Result<(), String> + 'static,
    ) -> Self {
        Self {
            title: title.into(),
            ok: ok.into(),
            other: String::new(),
            cancel: "Cancel".into(),
            danger: false,
            width: 460.0,
            params,
            image: Image::default(),
            error: String::new(),
            on_ok: Rc::new(on_ok),
            on_change: None,
            on_other: None,
            on_cancel: None,
            under: None,
        }
    }
    pub fn other(mut self, label: &str, f: impl Fn(&mut App) + 'static) -> Self {
        self.other = label.into();
        self.on_other = Some(Rc::new(f));
        self
    }
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
    pub fn changing(mut self, f: impl Fn(&mut App, &str, &Values) -> Option<Vec<Param>> + 'static) -> Self {
        self.on_change = Some(Rc::new(f));
        self
    }
    pub fn cancelled(mut self, f: impl Fn(&mut App) + 'static) -> Self {
        self.on_cancel = Some(Rc::new(f));
        self
    }
    /// Room the controls need. Notes wrap at roughly seven pixels a letter.
    fn height(&self) -> f32 {
        let one = |p: &Param| match p.kind.as_str() {
            "multiline" => 89.0,
            "picker" => 145.0,
            "header" => 33.0,
            "button" => 29.0,
            "note" => {
                let line = (self.width - 24.0) / 6.0;
                let rows: f32 = p
                    .label
                    .lines()
                    .map(|l| (l.chars().count() as f32 / line).ceil().max(1.0))
                    .sum();
                rows * 15.0 + 5.0
            }
            _ => 27.0,
        };
        (self.params.iter().map(one).sum::<f32>() + 20.0).min(620.0)
    }
}

impl App {
    pub fn show(&mut self, mut d: Dialog) {
        d.error.clear();
        self.dialog = Some(d);
        self.sync_dialog();
    }
    pub fn ask(
        &mut self,
        title: &str,
        ok: &str,
        params: Vec<Param>,
        f: impl Fn(&mut App, &Values) -> Result<(), String> + 'static,
    ) {
        self.show(Dialog::new(title, ok, params, f));
    }
    pub fn message(&mut self, title: &str, text: &str) {
        let mut d = Dialog::new(title, "Close", vec![p::note(text)], |_, _| Ok(()));
        d.cancel.clear();
        self.show(d);
    }

    pub fn sync_dialog(&mut self) {
        let Some(d) = &self.dialog else {
            self.global(|g| g.set_dialog_open(false));
            if let Some(ui) = self.ui.upgrade() {
                ui.invoke_focus_canvas();
            }
            return;
        };
        let info = DialogInfo {
            title: d.title.as_str().into(),
            ok: d.ok.as_str().into(),
            other: d.other.as_str().into(),
            cancel: d.cancel.as_str().into(),
            danger: d.danger,
            width: d.width,
            height: d.height(),
            ..Default::default()
        };
        self.global(|g| {
            g.set_dialog(info);
            crate::panels::sync(&g.get_dialog_params(), d.params.clone());
            g.set_dialog_error(d.error.as_str().into());
            g.set_dialog_image(d.image.clone());
            g.set_dialog_open(true);
        });
    }

    pub fn dialog_param(&mut self, id: &str, value: f32, text: &str, _done: bool) {
        let Some(d) = &mut self.dialog else { return };
        let Some(i) = d.params.iter().position(|p| p.id == id) else {
            return;
        };
        let x = &mut d.params[i];
        match x.kind.as_str() {
            "color" if text == "pick" => {
                let c = Values(&d.params).color(id);
                let id = id.to_string();
                let title = d.params[i].label.to_string();
                let under = self.dialog.take().map(Box::new);
                self.pick_color(&title, c, move |a, c, _| {
                    if let Some(p) = a
                        .dialog
                        .as_mut()
                        .and_then(|d| d.params.iter_mut().find(|p| p.id == id.as_str()))
                    {
                        p.color = p::to_color(c);
                    }
                });
                if let Some(d) = &mut self.dialog {
                    d.under = under;
                }
                return;
            }
            "text" | "number" | "multiline" | "search" => {
                x.text = text.into();
                x.value = value;
            }
            "picker" => {
                let (s, v) = text.split_once(',').unwrap_or(("0", "0"));
                (x.value, x.min, x.max) = (value, s.parse().unwrap_or(0.0), v.parse().unwrap_or(0.0));
            }
            "header" => x.open = value > 0.5,
            "button" => {}
            _ => x.value = value,
        }
        d.error.clear();
        let (f, params) = (d.on_change.clone(), d.params.clone());
        if let Some(new) = f.and_then(|f| f(self, id, &Values(&params)))
            && let Some(d) = &mut self.dialog
        {
            d.params = new;
        }
        self.sync_dialog();
    }

    pub fn dialog_done(&mut self, how: &str) {
        let Some(mut d) = self.dialog.take() else { return };
        let under = d.under.take();
        match how {
            "ok" => {
                // A colour picker answers the question below it, which must be back for that.
                self.dialog = under.map(|b| *b);
                let r = (d.on_ok.clone())(self, &Values(&d.params));
                if let Err(e) = r {
                    d.error = e;
                    d.under = self.dialog.take().map(Box::new);
                    self.dialog = Some(d);
                    self.sync_dialog();
                    return;
                }
            }
            _ => {
                self.dialog = under.map(|b| *b);
                let f = if how == "other" { d.on_other } else { d.on_cancel };
                if let Some(f) = f {
                    f(self);
                }
            }
        }
        self.sync_dialog();
    }

    /// Choose a colour. `set` is called while choosing and once at the end with `true`.
    pub fn pick_color(&mut self, title: &str, start: [f32; 3], set: impl Fn(&mut App, [f32; 3], bool) + 'static) {
        let set = Rc::new(set);
        let (live, back) = (set.clone(), set.clone());
        let params = |c: [f32; 3]| vec![p::picker("c", c), p::text("hex", "Hexadecimal", &p::to_hex(c))];
        let mut d = Dialog::new(title, "OK", params(start), move |a, v| {
            let c = v.color("c");
            set(a, c, true);
            Ok(())
        })
        .changing(move |a, id, v| {
            let c = if id == "hex" {
                p::from_hex(&v.text("hex"))?
            } else {
                v.color("c")
            };
            live(a, c, false);
            let mut new = params(c);
            if id == "c" {
                // Keep hue and saturation where the pointer put them, even for black and grey.
                let old = v.0.iter().find(|p| p.id == "c")?;
                new[0] = old.clone();
            }
            Some(new)
        })
        .cancelled(move |a| back(a, start, true));
        d.width = 340.0;
        self.show(d);
    }
}
