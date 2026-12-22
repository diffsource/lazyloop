//! Legt Symbol, Versionsdaten und Manifest in die exe. Dafür entsteht hier von Hand eine Objektdatei
//! mit .rsrc-Abschnitt, damit weder windres noch rc nötig sind.

use std::path::Path;
use std::{env, fs};

const ICON: &str = "assets/lazyloop.ico";
const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const RT_VERSION: u32 = 16;
const RT_MANIFEST: u32 = 24;

/// Die DPI-Einstellung fehlt hier mit Absicht, sie wird in main() gesetzt.
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="lazyloop" version="1.0.0.0"/>
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
    <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
  </requestedPrivileges></security></trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
    <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
  </application></compatibility>
</assembly>
"#;

/// Art, Nummer und Inhalt einer Ressource.
type Res = (u32, u32, Vec<u8>);

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed={ICON}");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // Kennung der Bauart und ihre Art, eine Adresse relativ zum Anfang der exe einzutragen.
    let (machine, reloc) = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => (0x8664, 3),
        Ok("aarch64") => (0xAA64, 2),
        Ok("x86") => (0x014C, 7),
        _ => return,
    };
    let mut res = vec![];
    match fs::read(ICON).ok().as_deref().and_then(icons) {
        Some(all) => res.extend(all),
        None => println!("cargo:warning={ICON} fehlt oder ist beschädigt, die exe bekommt kein Symbol"),
    }
    res.push((RT_VERSION, 1, version()));
    res.push((RT_MANIFEST, 1, MANIFEST.into()));
    let out = Path::new(&env::var("OUT_DIR").unwrap()).join("lazyloop-res.o");
    fs::write(&out, object(machine, reloc, &res)).unwrap();
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

/// Zerlegt eine ico-Datei in ihre Bilder und das Verzeichnis dazu.
fn icons(ico: &[u8]) -> Option<Vec<Res>> {
    let count = u16::from_le_bytes(ico.get(4..6)?.try_into().ok()?);
    let mut group = ico.get(..6)?.to_vec();
    let mut out = vec![];
    for i in 0..count as usize {
        let e = ico.get(6 + i * 16..22 + i * 16)?;
        let long = |at: usize| u32::from_le_bytes(e[at..at + 4].try_into().unwrap()) as usize;
        let id = i as u16 + 1;
        // Gleicher Eintrag wie in der Datei, nur steht am Ende die Nummer statt der Fundstelle.
        group.extend(&e[..12]);
        group.extend(id.to_le_bytes());
        out.push((RT_ICON, id as u32, ico.get(long(12)..long(12) + long(8))?.to_vec()));
    }
    out.push((RT_GROUP_ICON, 1, group));
    Some(out)
}

fn wide(s: &str) -> Vec<u8> {
    s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

fn pad(v: &mut Vec<u8>, to: usize) {
    v.resize(v.len().next_multiple_of(to), 0);
}

/// Knoten der Versionsdaten: Längen, Art (1 = Text), Name, Wert, Unterknoten.
fn node(name: &str, text: bool, value: &[u8], inner: &[Vec<u8>]) -> Vec<u8> {
    let len = if text { value.len() / 2 } else { value.len() } as u16;
    let mut v = vec![0, 0];
    v.extend(len.to_le_bytes());
    v.extend((text as u16).to_le_bytes());
    v.extend(wide(name));
    pad(&mut v, 4);
    v.extend(value);
    for n in inner {
        pad(&mut v, 4);
        v.extend(n);
    }
    let len = v.len() as u16;
    v[..2].copy_from_slice(&len.to_le_bytes());
    v
}

fn version() -> Vec<u8> {
    let var = |k: &str| env::var(k).unwrap_or_default();
    let part = |k: &str| var(k).parse::<u32>().unwrap_or(0);
    let (hi, lo) = (part("CARGO_PKG_VERSION_MAJOR") << 16 | part("CARGO_PKG_VERSION_MINOR"), part("CARGO_PKG_VERSION_PATCH") << 16);
    // Kennung, Aufbau 1.0, Datei- und Produktversion, Maske, Merkmale, Windows NT, Programm.
    let fixed = [0xFEEF_04BD, 0x0001_0000, hi, lo, hi, lo, 0x3F, 0, 0x0004_0004, 1, 0, 0, 0];
    let fixed: Vec<u8> = fixed.iter().flat_map(|v: &u32| v.to_le_bytes()).collect();
    let number = var("CARGO_PKG_VERSION");
    // FileDescription ist der Name, den der Task-Manager zeigt.
    let texts = [
        ("Comments", var("CARGO_PKG_DESCRIPTION")),
        ("FileDescription", "LazyLoop".into()),
        ("FileVersion", number.clone()),
        ("InternalName", "lazyloop".into()),
        ("OriginalFilename", "LazyLoop.exe".into()),
        ("ProductName", "LazyLoop".into()),
        ("ProductVersion", number),
    ];
    let texts: Vec<_> = texts.iter().filter(|t| !t.1.is_empty()).map(|(k, v)| node(k, true, &wide(v), &[])).collect();
    // Sprache neutral, Zeichensatz Unicode (0x04B0).
    let table = node("StringFileInfo", true, &[], &[node("000004B0", true, &[], &texts)]);
    let lang = node("VarFileInfo", true, &[], &[node("Translation", false, &[0, 0, 0xB0, 0x04], &[])]);
    node("VS_VERSION_INFO", false, &fixed, &[table, lang])
}

/// Verzeichnis einer Ebene: Kopf und je Eintrag Nummer und Fundstelle.
fn folder(entries: &[(u32, u32)]) -> Vec<u8> {
    let mut v = vec![0; 14];
    v.extend((entries.len() as u16).to_le_bytes());
    v.extend(entries.iter().flat_map(|(id, at)| [id.to_le_bytes(), at.to_le_bytes()].concat()));
    v
}

/// COFF-Objekt mit einem .rsrc-Abschnitt. `res` ist nach Art und Nummer sortiert.
fn object(machine: u16, reloc: u16, res: &[Res]) -> Vec<u8> {
    const SUB: u32 = 0x8000_0000;
    let mut kinds: Vec<u32> = res.iter().map(|r| r.0).collect();
    kinds.dedup();
    // Reihenfolge im Abschnitt: Arten, Nummern je Art, Sprachen je Nummer, Datenköpfe, Daten.
    let numbers = 16 + 8 * kinds.len();
    let langs = numbers + 16 * kinds.len() + 8 * res.len();
    let heads = langs + 24 * res.len();
    let mut data = vec![];
    let mut root = vec![];
    let mut second = vec![];
    for kind in &kinds {
        root.push((*kind, SUB | (numbers + second.len()) as u32));
        let own = res.iter().enumerate().filter(|(_, r)| r.0 == *kind);
        second.extend(folder(&own.map(|(i, r)| (r.1, SUB | (langs + 24 * i) as u32)).collect::<Vec<_>>()));
    }
    let mut sec = folder(&root);
    sec.extend(second);
    for i in 0..res.len() {
        sec.extend(folder(&[(0, (heads + 16 * i) as u32)]));
    }
    let start = (heads + 16 * res.len()).next_multiple_of(8);
    let mut relocs = vec![];
    for (i, r) in res.iter().enumerate() {
        relocs.extend(((heads + 16 * i) as u32).to_le_bytes());
        relocs.extend(0u32.to_le_bytes());
        relocs.extend(reloc.to_le_bytes());
        for v in [(start + data.len()) as u32, r.2.len() as u32, 0, 0] {
            sec.extend(v.to_le_bytes());
        }
        data.extend(&r.2);
        pad(&mut data, 8);
    }
    pad(&mut sec, 8);
    sec.extend(data);

    let (at_relocs, at_symbols) = ((60 + sec.len()) as u32, (60 + sec.len() + relocs.len()) as u32);
    let mut out = vec![];
    // Kopf: Bauart, ein Abschnitt, keine Uhrzeit, damit gleiche Quellen gleiche Dateien ergeben.
    out.extend([machine, 1].iter().flat_map(|v| v.to_le_bytes()));
    out.extend([0, at_symbols, 2, 0].iter().flat_map(|v: &u32| v.to_le_bytes()));
    out.extend(b".rsrc\0\0\0");
    out.extend([0, 0, sec.len() as u32, 60, at_relocs, 0].iter().flat_map(|v: &u32| v.to_le_bytes()));
    out.extend((res.len() as u16).to_le_bytes());
    out.extend([0, 0]);
    // Daten, nur lesbar, auf 4 Bytes ausgerichtet.
    out.extend(0x4030_0040u32.to_le_bytes());
    out.extend(&sec);
    out.extend(relocs);
    // Symbol des Abschnitts samt Zusatz, danach die leere Namensliste.
    out.extend(b".rsrc\0\0\0");
    out.extend([0, 0, 0, 0, 1, 0, 0, 0, 3, 1]);
    out.extend((sec.len() as u32).to_le_bytes());
    out.extend((res.len() as u16).to_le_bytes());
    out.extend([0; 12]);
    out.extend(4u32.to_le_bytes());
    out
}
