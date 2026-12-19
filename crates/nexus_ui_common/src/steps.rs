//! Starting something new, one screen of questions at a time. The server sends the steps, so nothing here knows about
//! businesses or apps, and it checks the answers again.

use std::collections::HashMap;

use nexus_protocol::{StartField, StartFlow, StartStep, When};
use serde_json::{json, Map, Value};

/// More options than this are searched rather than laid out, and then so many are shown.
const FEW: usize = 10;
const FOUND: usize = 6;
const MAX_ICON: usize = 32 * 1024;

/// A step, and the questions of it that are asked.
type Shown<'a> = (&'a StartStep, Vec<&'a StartField>);

#[derive(Debug, Default)]
pub struct Flow {
    /// The card it belongs to.
    pub way: String,
    pub submit: String,
    steps: Vec<StartStep>,
    answers: Map<String, Value>,
    at: usize,
    searched: HashMap<String, String>,
}

fn blank(answer: Option<&Value>) -> bool {
    match answer {
        None | Some(Value::Null | Value::Bool(false)) => true,
        Some(Value::String(text)) => text.trim().is_empty(),
        Some(Value::Array(all)) => all.is_empty(),
        _ => false,
    }
}

fn asked(when: &Option<When>, given: &Map<String, Value>) -> bool {
    let Some(when) = when else { return true };
    let is = |one: &Value| when.any.contains(&one.as_str().map_or_else(|| one.to_string(), str::to_string));
    match given.get(&when.field) {
        Some(Value::Array(all)) => all.iter().any(is),
        Some(one) => is(one),
        None => false,
    }
}

impl Flow {
    pub fn new(way: String, flow: StartFlow) -> Self {
        let fields = flow.steps.iter().flat_map(|step| &step.fields);
        let answers = fields.filter_map(|field| Some((field.id.clone(), field.default.clone().filter(|d| !d.is_null())?))).collect();
        Self { way, submit: flow.submit, steps: flow.steps, answers, ..Self::default() }
    }

    /// The steps to ask with these answers, and the answers that count: one to a question not asked does not.
    fn follow(&self) -> (Vec<Shown<'_>>, Map<String, Value>) {
        let (mut shown, mut given) = (Vec::new(), Map::new());
        for step in &self.steps {
            if !asked(&step.when, &given) {
                continue;
            }
            let mut fields = Vec::new();
            for field in step.fields.iter().filter(|field| drawn(&field.kind)) {
                if !asked(&field.when, &given) {
                    continue;
                }
                let answer = self.answers.get(&field.id);
                match field.kind.as_str() {
                    "switch" => drop(given.insert(field.id.clone(), json!(answer == Some(&Value::Bool(true))))),
                    "choices" if blank(answer) => drop(given.insert(field.id.clone(), json!([]))),
                    _ if !blank(answer) => drop(given.insert(field.id.clone(), answer.cloned().unwrap_or_default())),
                    _ => {}
                }
                fields.push(field);
            }
            if !fields.is_empty() {
                shown.push((step, fields));
            }
        }
        (shown, given)
    }

    pub fn current(&self) -> Option<Shown<'_>> {
        self.follow().0.into_iter().nth(self.at)
    }

    pub fn last(&self) -> bool {
        self.at + 1 >= self.follow().0.len()
    }

    /// Everything this step needs has an answer.
    pub fn complete(&self) -> bool {
        self.current().is_some_and(|(_, fields)| fields.iter().all(|f| !f.required || !blank(self.answers.get(&f.id))))
    }

    pub fn next(&mut self) {
        self.at += 1;
    }

    /// One step back; `false` on the first.
    pub fn back(&mut self) -> bool {
        let there = self.at > 0;
        self.at = self.at.saturating_sub(1);
        there
    }

    pub fn answers(&self) -> Map<String, Value> {
        self.follow().1
    }

    fn field(&self, id: &str) -> Option<&StartField> {
        self.steps.iter().flat_map(|step| &step.fields).find(|field| field.id == id)
    }

    pub fn value(&self, id: &str) -> String {
        match self.answers.get(id) {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        }
    }

    pub fn is_on(&self, id: &str, option: &str) -> bool {
        match self.answers.get(id) {
            Some(Value::Array(all)) => all.iter().any(|one| one == option),
            Some(one) => one == option,
            None => false,
        }
    }

    pub fn on(&self, id: &str) -> bool {
        self.answers.get(id) == Some(&Value::Bool(true))
    }

    /// Something typed. A number that is not one counts as no answer.
    pub fn write(&mut self, id: &str, text: &str) {
        let number = self.field(id).is_some_and(|field| field.kind == "number");
        let answer = if number { text.trim().replace(',', ".").parse::<f64>().map_or(Value::Null, |n| json!(n)) } else { json!(text) };
        self.answers.insert(id.into(), answer);
    }

    /// A switch, or an option of a list, was pressed.
    pub fn press(&mut self, id: &str, option: &str) {
        let Some(field) = self.field(id) else { return };
        let (kind, sets) = (field.kind.clone(), field.sets.get(option).cloned().unwrap_or_default());
        let answer = match kind.as_str() {
            "switch" => json!(!self.on(id)),
            "choices" => {
                let mut all: Vec<Value> = self.answers.get(id).and_then(Value::as_array).cloned().unwrap_or_default();
                let before = all.len();
                all.retain(|one| one != option);
                if all.len() == before {
                    all.push(json!(option));
                }
                Value::Array(all)
            }
            _ => json!(option),
        };
        self.answers.insert(id.into(), answer);
        self.answers.extend(sets);
    }

    pub fn search(&mut self, id: &str, text: &str) {
        self.searched.insert(id.into(), text.trim().to_lowercase());
    }

    /// The options to lay out: all of a short list; of a long one, what was searched for, the chosen ones first.
    pub fn options<'a>(&self, field: &'a StartField) -> Vec<&'a nexus_protocol::StartOption> {
        if !searched(field) {
            return field.options.iter().collect();
        }
        let query = self.searched.get(&field.id).map(String::as_str).unwrap_or_default();
        let (on, off): (Vec<_>, Vec<_>) = field.options.iter().partition(|option| self.is_on(&field.id, &option.id));
        let found = off.into_iter().filter(|option| option.label.to_lowercase().contains(query));
        on.into_iter().chain(found.take(FOUND)).collect()
    }
}

pub fn searched(field: &StartField) -> bool {
    field.options.len() > FEW
}

/// The kinds of question this version can draw. A newer server's are left out; it says so if it needed the answer.
fn drawn(kind: &str) -> bool {
    matches!(kind, "text" | "long_text" | "number" | "switch" | "choice" | "choices")
}

/// An icon from a server, when it is nothing but shapes: an SVG can name files on this device, and this one may not.
pub fn plain_svg(svg: &str) -> Option<&str> {
    let lower = svg.to_ascii_lowercase();
    let harmless = ["href", "<!", "<image", "<style", "<text", "<use", "url("].iter().all(|bad| !lower.contains(bad));
    (svg.len() <= MAX_ICON && svg.starts_with("<svg") && harmless).then_some(svg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow() -> Flow {
        let places: Vec<Value> = ["Gambia", "Ghana", "Guinea", "Kenya", "Mali", "Niger", "Nigeria", "Senegal", "Sweden", "Togo", "Uganda"].iter().map(|n| json!({ "id": n, "label": n })).collect();
        Flow::new(
            "business".into(),
            serde_json::from_value(json!({ "submit": "Create", "steps": [
                { "id": "about", "title": "Yours", "fields": [
                    { "id": "name", "label": "Name", "type": "text", "required": true },
                    { "id": "type", "label": "Type", "type": "choice", "required": true, "options": [{ "id": "shop", "label": "Shop" }], "sets": { "shop": { "apps": ["books"] } } }
                ] },
                { "id": "apps", "title": "Apps", "fields": [
                    { "id": "apps", "label": "Apps", "type": "choices", "default": ["chat"], "options": [{ "id": "books", "label": "Books" }, { "id": "chat", "label": "Chat" }] },
                    { "id": "new", "label": "From a newer server", "type": "map" }
                ] },
                { "id": "home", "title": "Where?", "when": { "field": "apps", "any": ["books"] }, "fields": [
                    { "id": "company.country", "label": "Country", "type": "choice", "required": true, "options": places },
                    { "id": "company.staff", "label": "Staff", "type": "number", "when": { "field": "company.country", "any": ["Gambia"] } }
                ] }
            ] }))
            .unwrap(),
        )
    }

    #[test]
    fn it_asks_what_the_answers_call_for_and_sends_only_those() {
        let mut flow = flow();
        assert_eq!(flow.answers(), *json!({ "apps": ["chat"] }).as_object().unwrap());
        assert!(!flow.complete());
        flow.write("name", "Kora");
        flow.press("type", "shop");
        assert!(flow.complete() && flow.is_on("apps", "books") && !flow.is_on("apps", "chat"));
        flow.next();
        assert_eq!(flow.current().unwrap().1.len(), 1, "a kind of question it cannot draw is left out");
        assert!(!flow.last());
        flow.next();
        assert!(flow.last() && !flow.complete());
        flow.press("company.country", "Gambia");
        flow.write("company.staff", "12");
        assert_eq!(flow.answers()["company.staff"], json!(12.0));
        flow.press("company.country", "Mali");
        assert!(!flow.answers().contains_key("company.staff"));
        // Taking the app away takes its questions and answers with it.
        assert!(flow.back());
        flow.press("apps", "books");
        assert!(flow.last() && !flow.answers().contains_key("company.country"));
        assert!(flow.back() && !flow.back());
    }

    #[test]
    fn a_long_list_is_searched_and_keeps_the_choice_in_view() {
        let mut flow = flow();
        flow.press("company.country", "Togo");
        flow.search("company.country", " ni");
        let field = flow.field("company.country").unwrap();
        let labels: Vec<&str> = flow.options(field).iter().map(|o| o.label.as_str()).collect();
        assert_eq!(labels, ["Togo", "Niger", "Nigeria"]);
    }

    #[test]
    fn only_plain_shapes_are_drawn() {
        assert!(plain_svg("<svg viewBox=\"0 0 1 1\"><path d=\"M0 0\"/></svg>").is_some());
        for bad in ["<svg><image href=\"/etc/passwd\"/></svg>", "<!DOCTYPE svg><svg/>", "<svg><path fill=\"URL(#a)\"/></svg>", "x", ""] {
            assert!(plain_svg(bad).is_none(), "{bad}");
        }
    }
}
