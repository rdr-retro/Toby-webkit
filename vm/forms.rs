//! Formularios: qué controles hay en la página, qué valor tienen y qué petición
//! sale al enviarlos. No sabe nada de ventanas ni de dibujo.
use super::{encode_field, resolve_url, select_choices, Element, Node};
use std::collections::HashMap;

#[derive(Debug, Clone, Default)]
pub(crate) struct Form {
    pub action: String,
    pub post: bool,
    pub multipart: bool,
    /// `method=dialog` o un destino que no es una página: no se envía.
    pub inert: bool,
    /// Nombre interno del elemento.
    pub handle: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Control {
    pub form: Option<usize>,
    pub tag: String,
    pub kind: String,
    pub name: String,
    pub value: String,
    pub checked: bool,
    /// Texto, valor y si está elegida.
    pub choices: Vec<(String, String, bool)>,
    pub disabled: bool,
    pub readonly: bool,
    pub multiline: bool,
    pub autofocus: bool,
    pub limit: Option<usize>,
    pub handle: String,
    /// Lo que un botón de envío cambia de su formulario.
    action: Option<String>,
    method: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Request {
    pub url: String,
    /// Tipo y contenido; `None` es un GET.
    pub body: Option<(String, Vec<u8>)>,
}

impl Control {
    /// Se puede escribir en él.
    pub fn writable(&self) -> bool {
        self.tag == "textarea"
            || self.tag == "input"
                && !matches!(self.kind.as_str(), "hidden" | "checkbox" | "radio" | "submit" | "button" | "reset" | "image" | "file" | "range" | "color")
    }
    pub fn submits(&self) -> bool {
        matches!(self.kind.as_str(), "submit" | "image") && matches!(self.tag.as_str(), "input" | "button")
    }
    pub fn focusable(&self) -> bool {
        !self.disabled && self.kind != "hidden"
    }
    fn fields(&self, pressed: bool) -> Vec<(String, String)> {
        if self.disabled || self.name.is_empty() && self.kind != "image" {
            return vec![];
        }
        let one = |v: &str| vec![(self.name.clone(), v.to_owned())];
        match self.kind.as_str() {
            _ if self.tag == "select" => {
                self.choices.iter().filter(|c| c.2).map(|c| (self.name.clone(), c.1.clone())).collect()
            }
            "checkbox" | "radio" if !self.checked => vec![],
            "image" if pressed => {
                let at = |axis| if self.name.is_empty() { axis } else { format!("{}.{axis}", self.name) };
                vec![(at("x".to_owned()), "0".into()), (at("y".to_owned()), "0".into())]
            }
            "submit" if pressed => one(&self.value),
            "submit" | "button" | "reset" | "image" => vec![],
            _ if self.multiline => one(&self.value.replace("\r\n", "\n").replace('\n', "\r\n")),
            _ => one(&self.value),
        }
    }
}

/// Todos los formularios y controles en el orden de la página, y a qué control
/// lleva cada elemento (el propio control o la etiqueta que lo nombra).
#[derive(Default)]
pub(super) struct Found {
    pub forms: Vec<Form>,
    pub controls: Vec<Control>,
    pub owner: HashMap<*const Element, usize>,
}

pub(super) fn collect(root: &Node, base: &str) -> Found {
    let mut found = Found::default();
    let (mut form_ids, mut ids) = (HashMap::new(), HashMap::new());
    list_forms(root, base, &mut found.forms, &mut form_ids);
    let mut seen = 0;
    walk(root, None, false, &form_ids, &mut seen, &mut ids, &mut found);
    labels(root, &ids, &mut found.owner);
    // En un grupo de opciones, como mucho una marcada: la última.
    for i in (0..found.controls.len()).rev() {
        if found.controls[i].checked { keep_one(&mut found.controls, i) }
    }
    found
}

fn list_forms(node: &Node, base: &str, forms: &mut Vec<Form>, ids: &mut HashMap<String, usize>) {
    let Node::Element(el) = node else { return };
    if el.tag == "template" { return }
    if el.tag == "form" {
        if let Some(id) = el.attr("id") { ids.entry(id.to_owned()).or_insert(forms.len()); }
        let method = el.attr("method").unwrap_or("").trim().to_ascii_lowercase();
        let action = resolve_url(base, el.attr("action").filter(|a| !a.trim().is_empty()).unwrap_or(base));
        forms.push(Form {
            inert: method == "dialog" || !web_page(&action),
            post: method == "post",
            multipart: el.attr("enctype").is_some_and(|e| e.trim().eq_ignore_ascii_case("multipart/form-data")),
            action,
            handle: el.handle.clone().unwrap_or_default(),
        });
    }
    for child in &el.children { list_forms(child, base, forms, ids) }
}

fn web_page(url: &str) -> bool { url.starts_with("https://") || url.starts_with("http://") }

fn walk(node: &Node, form: Option<usize>, off: bool, form_ids: &HashMap<String, usize>, seen: &mut usize, ids: &mut HashMap<String, usize>, out: &mut Found) {
    let Node::Element(el) = node else { return };
    if el.tag == "template" { return }
    let mut form = form;
    if el.tag == "form" {
        form = Some(*seen);
        *seen += 1;
    }
    let off = off || el.tag == "fieldset" && el.attr("disabled").is_some();
    if matches!(el.tag.as_str(), "input" | "textarea" | "select" | "button") {
        let usual = match el.tag.as_str() { "button" => "submit", "input" => "text", _ => "" };
        let kind = match el.tag.as_str() {
            "input" | "button" => el.attr("type").map(|t| t.trim().to_ascii_lowercase()).filter(|t| !t.is_empty()).unwrap_or(usual.into()),
            _ => String::new(),
        };
        let mut choices = if el.tag == "select" { select_choices(el) } else { vec![] };
        if el.attr("multiple").is_none() && !choices.is_empty() {
            let chosen = choices.iter().rposition(|c| c.2).unwrap_or(0);
            for (i, c) in choices.iter_mut().enumerate() { c.2 = i == chosen }
        }
        let value = match el.tag.as_str() {
            // El primer salto de línea de un textarea no cuenta.
            "textarea" => match el.attr("value") {
                Some(v) => v.to_owned(),
                None => { let t = el.text(); t.strip_prefix('\n').map(str::to_owned).unwrap_or(t) }
            },
            _ if matches!(kind.as_str(), "checkbox" | "radio") => el.attr("value").unwrap_or("on").into(),
            _ => el.attr("value").unwrap_or("").into(),
        };
        let index = out.controls.len();
        out.owner.insert(&**el, index);
        if let Some(id) = el.attr("id") { ids.entry(id.to_owned()).or_insert(index); }
        out.controls.push(Control {
            form: match el.attr("form") { Some(id) => form_ids.get(id).copied(), None => form },
            tag: el.tag.clone(),
            name: el.attr("name").unwrap_or("").into(),
            value,
            checked: el.attr("checked").is_some(),
            choices,
            disabled: off || el.attr("disabled").is_some(),
            readonly: el.attr("readonly").is_some(),
            multiline: el.tag == "textarea" && !el.attr("rows").is_some_and(|r| r.trim() == "1"),
            autofocus: el.attr("autofocus").is_some(),
            limit: el.attr("maxlength").and_then(|n| n.trim().parse().ok()),
            action: el.attr("formaction").map(str::to_owned),
            method: el.attr("formmethod").map(|m| m.trim().to_ascii_lowercase()),
            kind,
            handle: el.handle.clone().unwrap_or_default(),
        });
    }
    for child in &el.children { walk(child, form, off, form_ids, seen, ids, out) }
}

fn labels(node: &Node, ids: &HashMap<String, usize>, owner: &mut HashMap<*const Element, usize>) {
    fn first(el: &Element, owner: &HashMap<*const Element, usize>) -> Option<usize> {
        owner.get(&(el as *const Element)).copied().or_else(|| el.children.iter().find_map(|c| match c {
            Node::Element(c) => first(c, owner),
            _ => None,
        }))
    }
    let Node::Element(el) = node else { return };
    if el.tag == "label" {
        let target = match el.attr("for") { Some(id) => ids.get(id).copied(), None => first(el, owner) };
        if let Some(t) = target { owner.insert(&**el, t); }
    }
    for child in &el.children { labels(child, ids, owner) }
}

/// Al marcar una opción se desmarcan las demás de su grupo.
pub(crate) fn keep_one(controls: &mut [Control], chosen: usize) {
    let (form, name) = (controls[chosen].form, controls[chosen].name.clone());
    if controls[chosen].kind != "radio" || name.is_empty() { return }
    for (i, c) in controls.iter_mut().enumerate() {
        if i != chosen && c.kind == "radio" && c.form == form && c.name == name { c.checked = false }
    }
}

/// Botón que se pulsa solo al dar a Intro en un campo de texto.
pub(crate) fn default_button(controls: &[Control], form: usize) -> Option<usize> {
    controls.iter().position(|c| c.form == Some(form) && c.submits())
}

pub(crate) fn request(forms: &[Form], controls: &[Control], form: usize, pressed: Option<usize>, base: &str) -> Option<Request> {
    let f = forms.get(form)?;
    let button = pressed.and_then(|i| controls.get(i));
    let action = match button.and_then(|b| b.action.as_deref()) { Some(a) => resolve_url(base, a), None => f.action.clone() };
    let method = button.and_then(|b| b.method.as_deref());
    if !web_page(&action) || method == Some("dialog") || f.inert && button.is_none_or(|b| b.action.is_none()) { return None }
    let post = method.map_or(f.post, |m| m == "post");
    let fields = controls.iter().enumerate().filter(|(_, c)| c.form == Some(form)).flat_map(|(i, c)| c.fields(pressed == Some(i))).collect::<Vec<_>>();
    let action = action.split('#').next().unwrap_or("").to_owned();
    let pairs = || fields.iter().map(|(k, v)| format!("{}={}", encode_field(k), encode_field(v))).collect::<Vec<_>>().join("&");
    Some(if !post {
        Request { url: format!("{}?{}", action.split('?').next().unwrap_or(""), pairs()), body: None }
    } else if f.multipart {
        // El separador no puede salir dentro de ningún valor.
        let mut mark = String::from("----toby");
        while fields.iter().any(|(k, v)| v.contains(&mark) || k.contains(&mark)) { mark.push('x') }
        let mut body = String::new();
        for (k, v) in &fields {
            let k = k.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A");
            body += &format!("--{mark}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n");
        }
        body += &format!("--{mark}--\r\n");
        Request { url: action, body: Some((format!("multipart/form-data; boundary={mark}"), body.into_bytes())) }
    } else {
        Request { url: action, body: Some(("application/x-www-form-urlencoded".into(), pairs().into_bytes())) }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const BASE: &str = "https://e.org/a/b?x=1#z";
    fn page(html: &str) -> crate::web::Page { crate::web::render_with_scripts(html, BASE, 1., false) }

    #[test]
    fn get_sends_every_field_in_order() {
        let p = page("<form action='/s?old=1#f'><input type=hidden name=h value=1><textarea name=q rows=1>\nun gato</textarea>\
            <input type=checkbox name=c checked><input type=checkbox name=no><input name=off value=x disabled>\
            <select name=l><option value=a>A<option value=b>B</select><button name=go value=1>Ir</button><button name=other value=2>No</button></form><input name=fuera value=1>");
        let b = default_button(&p.controls, 0);
        assert_eq!(request(&p.sending, &p.controls, 0, b, BASE).unwrap(), Request { url: "https://e.org/s?h=1&q=un+gato&c=on&l=a&go=1".into(), body: None });
        assert!(!p.controls[1].multiline && p.controls[1].writable());
    }

    #[test]
    fn post_buttons_groups_and_outside_controls() {
        let p = page("<input name=lejos form=f value='ñ&'><form id=f method=post><input type=radio name=r value=1 checked><input type=radio name=r value=2 checked>\
            <button formaction='https://otra.org/x' formmethod=get>G</button></form>");
        let r = request(&p.sending, &p.controls, 0, None, BASE).unwrap();
        assert_eq!(r.url, "https://e.org/a/b?x=1");
        assert_eq!(r.body.unwrap(), ("application/x-www-form-urlencoded".into(), b"lejos=%C3%B1%26&r=2".to_vec()));
        assert_eq!(request(&p.sending, &p.controls, 0, Some(3), BASE).unwrap().url, "https://otra.org/x?lejos=%C3%B1%26&r=2");
    }

    #[test]
    fn multipart_and_forms_that_do_not_send() {
        let p = page("<form method=post enctype=multipart/form-data><input name=a value=b></form><form action='javascript:x()'></form><form method=dialog></form>");
        let (kind, body) = request(&p.sending, &p.controls, 0, None, BASE).unwrap().body.unwrap();
        assert_eq!(kind, "multipart/form-data; boundary=----toby");
        assert_eq!(String::from_utf8(body).unwrap(), "------toby\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nb\r\n------toby--\r\n");
        assert!(request(&p.sending, &p.controls, 1, None, BASE).is_none() && request(&p.sending, &p.controls, 2, None, BASE).is_none());
    }

    #[test]
    fn labels_lead_to_their_control() {
        let p = page("<label for=k>Uno</label><label>Dos <input type=checkbox></label><input id=k>");
        let to = p.visuals.iter().filter_map(|v| match &**v { crate::web::Visual::Box { tag, control, .. } if tag == "label" => Some(*control), _ => None }).collect::<Vec<_>>();
        assert_eq!(to, [Some(1), Some(0)]);
    }
}
