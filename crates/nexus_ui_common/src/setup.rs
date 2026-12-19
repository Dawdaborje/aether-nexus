//! `setup.xml` version 2: the look, words and buttons of the welcome screen (docs/design/first-run-and-sign-up.md section
//! 6). Only `build.rs` uses this; nothing of it is in the app. Everything comes from closed lists, so the file cannot hold
//! code, and a mistake stops the build with its file and line.

use std::path::{Path, PathBuf};

use roxmltree::{Document, Node};

const LAYOUTS: &[&str] = &["picture", "center", "split"];
const ACTIONS: &[&str] = &["sign_up", "sign_in", "browse_shops", "change_server", "scan", "about"];
const STYLES: &[&str] = &["plain", "primary", "link"];
const ALIGNS: &[&str] = &["center", "bottom"];
const IMAGES: &[&str] = &["svg", "png", "jpg", "jpeg"];
const MAX_BUTTONS: usize = 4;
const MAX_TITLE: usize = 40;
const MAX_TEXT: usize = 120;
const MAX_LABEL: usize = 30;
const MAX_IMAGE: u64 = 512 * 1024;
const MAX_RADIUS: u32 = 32;
const MIN_CONTRAST: f64 = 4.5;

type Rgb = [u8; 3];

/// What the build needs of it: the Slint source of the welcome screen's settings, and the images to watch for changes.
pub struct Output {
    pub slint: String,
    pub images: Vec<PathBuf>,
}

/// `dir` holds the file and its images; `logo` is used when the file names none; `app_name` is the app's name.
pub fn generate(xml: &str, dir: &Path, logo: &Path, app_name: &str) -> Result<Output, String> {
    let doc = Document::parse(xml).map_err(|e| format!("{}: {e}", e.pos().row))?;
    let root = doc.root_element();
    let at = |n: Node, message: String| format!("{}: {message}", doc.text_pos_at(n.range().start).row);

    if !root.has_tag_name("setup") {
        return Err(at(root, format!("expected <setup>, found <{}>", root.tag_name().name())));
    }
    if root.attribute("version") != Some("2") {
        return Err(at(root, "expected <setup version=\"2\">".into()));
    }
    known(&root, &["version"], &["theme", "logo", "welcome"]).map_err(|e| at(root, e))?;
    let only = |name: &str| -> Result<Option<Node>, String> {
        let mut found = root.children().filter(|n| n.has_tag_name(name));
        let first = found.next();
        match found.next() {
            Some(again) => Err(at(again, format!("<{name}> is there twice"))),
            None => Ok(first),
        }
    };
    let need = |name: &str| only(name)?.ok_or_else(|| at(root, format!("<{name}> is missing")));

    let mut images = Vec::new();
    let mut image = |n: Node, name: &str| -> Result<String, String> {
        let path = own_image(dir, name).map_err(|e| at(n, e))?;
        images.push(path.clone());
        Ok(image_url(&path))
    };

    // --- theme
    let theme = need("theme")?;
    known(&theme, &["background", "text", "primary", "on_primary", "panel", "link", "radius"], &[]).map_err(|e| at(theme, e))?;
    let colour = |name: &str| attribute(&theme, name).and_then(|v| rgb(v).ok_or_else(|| format!("{name} must look like #rrggbb, got {v:?}"))).map_err(|e| at(theme, e));
    let (background, text, primary) = (colour("background")?, colour("text")?, colour("primary")?);
    let (on_primary, panel) = (colour("on_primary")?, colour("panel")?);
    let link = if theme.has_attribute("link") { colour("link")? } else { primary };
    for (a, b, names) in [(text, background, "text on background"), (on_primary, primary, "on_primary on primary"), (link, background, "link on background")] {
        let ratio = contrast(a, b);
        if ratio < MIN_CONTRAST {
            return Err(at(theme, format!("{names} is hard to read: {ratio:.1} to 1, and it must be at least {MIN_CONTRAST} to 1")));
        }
    }
    // The quieter text and the lines follow from the two main colours, so a builder cannot pick an unreadable one.
    let muted = Some(mix(text, background, 0.72)).filter(|m| contrast(*m, background) >= MIN_CONTRAST).unwrap_or(text);
    let line = mix(text, background, 0.14);
    let radius: u32 = attribute(&theme, "radius")
        .and_then(|v| v.parse().ok().filter(|r| *r <= MAX_RADIUS).ok_or_else(|| format!("radius must be a whole number up to {MAX_RADIUS}, got {v:?}")))
        .map_err(|e| at(theme, e))?;

    // --- logo
    let logo = match only("logo")? {
        Some(n) => {
            known(&n, &["src"], &[]).map_err(|e| at(n, e))?;
            image(n, attribute(&n, "src").map_err(|e| at(n, e))?)?
        }
        None => image_url(logo),
    };

    // --- welcome
    let welcome = need("welcome")?;
    let w = |e: String| at(welcome, e);
    known(&welcome, &["layout", "picture", "align", "title", "text"], &["button"]).map_err(w)?;
    let layout = one_of("layout", attribute(&welcome, "layout").map_err(w)?, LAYOUTS).map_err(w)?;
    let align = one_of("align", welcome.attribute("align").unwrap_or("center"), ALIGNS).map_err(w)?;
    let picture = welcome.attribute("picture").unwrap_or("logo");
    let is_logo = picture == "logo";
    let picture = if is_logo { logo.clone() } else { image(welcome, picture)? };
    let title = words(&welcome, "title", MAX_TITLE).map_err(w)?;
    let subtitle = words(&welcome, "text", MAX_TEXT).map_err(w)?;

    let mut buttons = Vec::new();
    let mut actions = Vec::new();
    for n in welcome.children().filter(|n| n.has_tag_name("button")) {
        let b = |e: String| at(n, e);
        known(&n, &["action", "label", "style"], &[]).map_err(b)?;
        let action = one_of("action", attribute(&n, "action").map_err(b)?, ACTIONS).map_err(b)?;
        let style = one_of("style", n.attribute("style").unwrap_or("plain"), STYLES).map_err(b)?;
        let label = words(&n, "label", MAX_LABEL).map_err(b)?;
        if actions.contains(&action) {
            return Err(b(format!("a button for {action} is there twice")));
        }
        actions.push(action);
        buttons.push(format!("{{ action: {}, label: {}, style: {} }}", literal(action), literal(label), literal(style)));
    }
    if buttons.len() > MAX_BUTTONS {
        return Err(w(format!("at most {MAX_BUTTONS} buttons, found {}", buttons.len())));
    }
    if !actions.contains(&"sign_in") {
        return Err(w("a button with action=\"sign_in\" is missing: nobody could get in".into()));
    }

    let mut slint = String::from("export struct WelcomeButton { action: string, label: string, style: string }\nexport global Setup {\n");
    let mut put = |kind: &str, name: &str, value: String| slint += &format!("    out property <{kind}> {name}: {value};\n");
    for (name, value) in [
        ("background", background), ("text", text), ("muted", muted), ("line", line), ("link", link), ("primary", primary),
        ("on-primary", on_primary), ("panel", panel),
    ] {
        put("color", name, hex(value));
    }
    put("length", "radius", format!("{radius}px"));
    put("image", "logo", logo);
    put("image", "picture", picture);
    put("bool", "picture-is-logo", is_logo.to_string());
    put("string", "layout", literal(layout));
    put("string", "align", literal(align));
    put("string", "title", literal(title));
    put("string", "subtitle", literal(subtitle));
    put("string", "app-name", literal(app_name));
    put("[WelcomeButton]", "buttons", format!("[{}]", buttons.join(", ")));
    slint += "}\n";
    Ok(Output { slint, images })
}

/// Only these attributes and elements, and no loose words between them.
fn known(node: &Node, attributes: &[&str], elements: &[&str]) -> Result<(), String> {
    let tag = node.tag_name().name();
    for a in node.attributes() {
        if a.namespace().is_some() || !attributes.contains(&a.name()) {
            return Err(format!("<{tag}> has no attribute {:?} (it has: {})", a.name(), attributes.join(", ")));
        }
    }
    for child in node.children() {
        if child.is_element() && (child.tag_name().namespace().is_some() || !elements.contains(&child.tag_name().name())) {
            return Err(format!("<{}> cannot be inside <{tag}>", child.tag_name().name()));
        }
        if child.is_text() && !child.text().unwrap_or("").trim().is_empty() {
            return Err(format!("<{tag}> cannot hold text"));
        }
    }
    Ok(())
}

fn attribute<'a>(node: &Node<'a, '_>, name: &str) -> Result<&'a str, String> {
    node.attribute(name).ok_or_else(|| format!("<{}> needs {name}=\"...\"", node.tag_name().name()))
}

fn one_of<'a>(name: &str, value: &'a str, list: &[&str]) -> Result<&'a str, String> {
    if list.contains(&value) { Ok(value) } else { Err(format!("{name} {value:?} is not one of: {}", list.join(", "))) }
}

fn words<'a>(node: &Node<'a, '_>, name: &str, max: usize) -> Result<&'a str, String> {
    let value = attribute(node, name)?;
    match value.chars().count() {
        _ if value.trim().is_empty() => Err(format!("{name} is empty")),
        _ if value.chars().any(char::is_control) => Err(format!("{name} has a line break or another control character")),
        n if n > max => Err(format!("{name} has {n} characters, and at most {max} fit")),
        _ => Ok(value),
    }
}

/// An image file next to `setup.xml`: a plain file name, so never a web address or a path out of the folder.
fn own_image(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    let extension = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    if name.starts_with('.') || !name.chars().all(plain) || !IMAGES.contains(&extension.as_str()) {
        return Err(format!("image {name:?} must be the name of an {} file in the same folder", IMAGES.join(", ")));
    }
    let path = dir.join(name).canonicalize().map_err(|e| format!("image {name:?}: {e}"))?;
    let size = std::fs::metadata(&path).map_err(|e| format!("image {name:?}: {e}"))?.len();
    if size > MAX_IMAGE {
        return Err(format!("image {name:?} is {} KB, and at most {} KB fit", size.div_ceil(1024), MAX_IMAGE / 1024));
    }
    Ok(path)
}

fn image_url(path: &Path) -> String {
    format!("@image-url({})", literal(&path.display().to_string()))
}

fn literal(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn rgb(value: &str) -> Option<Rgb> {
    let digits = value.strip_prefix('#').filter(|d| d.len() == 6 && d.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let part = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
    Some([part(0)?, part(2)?, part(4)?])
}

fn hex([r, g, b]: Rgb) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn mix(a: Rgb, b: Rgb, share: f64) -> Rgb {
    std::array::from_fn(|i| (f64::from(a[i]) * share + f64::from(b[i]) * (1.0 - share)).round() as u8)
}

/// WCAG 2 contrast, 1 to 21.
fn contrast(a: Rgb, b: Rgb) -> f64 {
    let light = |c: Rgb| {
        let [r, g, b] = c.map(|v| {
            let v = f64::from(v) / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/setup").join(name)
    }

    fn build(dir: &Path, file: &str) -> Result<Output, String> {
        let xml = std::fs::read_to_string(dir.join(file)).unwrap();
        generate(&xml, dir, &folder("good/logo.svg"), "Test")
    }

    #[test]
    fn the_shipped_file_and_the_documented_one_build() {
        let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../setup_screen");
        build(&shipped, "setup.xml").map_err(|e| panic!("{e}")).ok();
        let out = build(&folder("good"), "setup.xml").map_err(|e| panic!("{e}")).ok().unwrap();
        assert!(out.slint.contains("out property <string> title: \"Bakau \\\"Clinic\\\" \\\\{x}\";"), "{}", out.slint);
        assert!(out.slint.contains("action: \"sign_in\", label: \"Log in\", style: \"plain\""), "{}", out.slint);
        assert_eq!(out.images.len(), 1);
    }

    /// Each file in tests/setup/bad breaks one rule. Its first line says where and with which words the build must stop.
    #[test]
    fn every_broken_rule_stops_the_build_with_its_line() {
        let dir = folder("bad");
        let mut seen = 0;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if !name.ends_with(".xml") {
                continue;
            }
            let text = std::fs::read_to_string(dir.join(&name)).unwrap();
            let want = text.lines().next().unwrap().trim_start_matches("<!-- ").trim_end_matches(" -->").to_string();
            let got = build(&dir, &name).err().unwrap_or_else(|| panic!("{name} built, but must stop: {want}"));
            assert!(got.starts_with(&want), "{name}\n  want {want}\n  got  {got}");
            seen += 1;
        }
        assert!(seen >= 20, "only {seen} files");
    }

    #[test]
    fn an_image_that_is_too_big_stops_the_build() {
        let dir = std::env::temp_dir().join(format!("nexus-setup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("big.png"), vec![0u8; MAX_IMAGE as usize + 1]).unwrap();
        std::fs::write(dir.join("fits.png"), vec![0u8; MAX_IMAGE as usize]).unwrap();
        let (big, fits) = (own_image(&dir, "big.png"), own_image(&dir, "fits.png"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(big.unwrap_err().contains("513 KB"));
        assert!(fits.is_ok());
    }

    #[test]
    fn contrast_is_the_wcag_one() {
        assert_eq!(contrast([0; 3], [255; 3]).round(), 21.0);
        assert_eq!(contrast([9; 3], [9; 3]), 1.0);
    }
}
