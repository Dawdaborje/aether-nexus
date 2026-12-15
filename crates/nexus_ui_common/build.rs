//! Compiles the Slint UI, first turning the setup-screen XML (style and wording) into `setup.slint`.
//! The folder comes from `[ui] setup_screen` in `$NEXUS_CONFIG` / `nexus.toml` / `nexus.example.toml`
//! (relative to that file), so it is fixed at build time.
use std::path::{Path, PathBuf};
use std::{env, fs};

fn main() {
    let root = Path::new("../..");
    let config = env::var_os("NEXUS_CONFIG").map(PathBuf::from).into_iter()
        .chain([root.join("nexus.toml"), root.join("nexus.example.toml")])
        .find(|p| p.exists());
    println!("cargo:rerun-if-env-changed=NEXUS_CONFIG");
    println!("cargo:rerun-if-changed=../../nexus.toml");
    println!("cargo:rerun-if-changed=../../nexus.example.toml");

    let mut dir = root.join("setup_screen");
    if let Some(cfg) = config {
        let toml: toml::Table = fs::read_to_string(&cfg).unwrap().parse().unwrap_or_else(|e| panic!("{}: {e}", cfg.display()));
        if let Some(p) = toml.get("ui").and_then(|u| u.get("setup_screen")).and_then(|p| p.as_str()) {
            dir = cfg.parent().unwrap().join(p);
        }
    }
    let file = dir.join("setup.xml");
    println!("cargo:rerun-if-changed={}", file.display());
    let text = fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("setup.slint"), generate(&text, &dir).unwrap_or_else(|e| panic!("{}: {e}", file.display()))).unwrap();

    slint_build::compile_with_config("ui/main.slint", slint_build::CompilerConfiguration::new().with_include_paths(vec![out]))
        .expect("slint compile");
}

/// Every XML attribute the UI reads: (tag, attribute, kind). A missing or malformed one fails the build.
const SPEC: &[(&str, &str, Kind)] = &[
    ("theme", "bg", Kind::Colour), ("theme", "backdrop", Kind::Colour), ("theme", "surface", Kind::Colour),
    ("theme", "text", Kind::Colour), ("theme", "muted", Kind::Colour), ("theme", "accent", Kind::Colour),
    ("theme", "error", Kind::Colour), ("theme", "pad", Kind::Px), ("theme", "button-radius", Kind::Px),
    ("card", "width", Kind::Px), ("card", "radius", Kind::Px), ("card", "pad", Kind::Px),
    ("card", "border", Kind::Colour), ("card", "shadow", Kind::Colour),
    ("logo", "src", Kind::Image), ("logo", "size", Kind::Px),
    ("connect", "title", Kind::Text), ("connect", "subtitle", Kind::Text),
    ("connect", "tab-default", Kind::Text), ("connect", "tab-custom", Kind::Text),
    ("connect", "button", Kind::Text), ("connect", "busy", Kind::Text),
    ("code", "title", Kind::Text), ("code", "open", Kind::Text),
    ("code", "enter", Kind::Text), ("code", "waiting", Kind::Text), ("code", "copy", Kind::Text),
];

#[derive(Clone, Copy)]
enum Kind { Colour, Px, Text, Image }

/// `dir` is the folder holding the XML, for resolving the logo path.
fn generate(xml: &str, dir: &Path) -> Result<String, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let mut s = String::from("export global Setup {\n");
    for &(tag, name, kind) in SPEC {
        let v = doc.descendants().find(|n| n.has_tag_name(tag)).and_then(|n| n.attribute(name))
            .ok_or_else(|| format!("<{tag} {name}=...> is missing"))?;
        let prop = if tag == "theme" { name.to_string() } else { format!("{tag}-{name}") };
        let (ty, lit) = match kind {
            Kind::Colour => {
                if !(matches!(v.len(), 7 | 9) && v.starts_with('#') && v[1..].chars().all(|c| c.is_ascii_hexdigit())) {
                    return Err(format!("<{tag} {name}> must look like #rrggbb or #rrggbbaa, got {v:?}"));
                }
                ("color", v.to_string())
            }
            Kind::Px => {
                let n: u32 = v.parse().map_err(|_| format!("<{tag} {name}> must be a whole number, got {v:?}"))?;
                ("length", format!("{n}px"))
            }
            Kind::Text => ("string", format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))),
            Kind::Image => {
                let path = dir.join(v).canonicalize().map_err(|e| format!("<{tag} {name}> {v:?}: {e}"))?;
                ("image", format!("@image-url(\"{}\")", path.display()))
            }
        };
        s += &format!("    out property <{ty}> {prop}: {lit};\n");
    }
    Ok(s + "}\n")
}

#[cfg(test)]
mod tests {
    #[test]
    fn rejects_a_bad_colour() {
        assert!(super::generate(r##"<setup><theme bg="red"/></setup>"##, std::path::Path::new(".")).is_err());
    }
}
