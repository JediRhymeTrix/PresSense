use std::{collections::BTreeSet, env, fmt::Write, fs, path::PathBuf};

struct Entry<'a> {
    identifier: &'a str,
    name: &'a str,
    surfaces: u8,
}

fn read_contract(src: &str) -> (Vec<Entry<'_>>, Vec<Entry<'_>>) {
    let mut events = Vec::new();
    let mut actions = Vec::new();
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    for line in src.lines().map(str::trim).filter(|s| !s.is_empty() && !s.starts_with("//")) {
        let (kind, value) = line.split_once('(').expect("event descriptor macro");
        let values: Vec<_> = value.strip_suffix(')').expect("event descriptor terminator").split(',').map(str::trim).collect();
        let event = match kind {
            "PRESSENSE_DEVELOPER_EVENT" | "PRESSENSE_DESKTOP_DEVELOPER_EVENT" => true,
            "PRESSENSE_DEVELOPER_ACTION" => false,
            _ => panic!("unknown developer descriptor kind"),
        };
        assert_eq!(values.len(), if event { 7 } else { 2 }, "declare every event surface explicitly");
        let identifier = values[0];
        assert!(identifier.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
            && identifier.bytes().all(|b| b.is_ascii_alphanumeric()), "invalid descriptor id");
        let name = values[1].strip_prefix('"').and_then(|s| s.strip_suffix('"')).expect("quoted wire name");
        assert!(!name.is_empty() && name.len() <= 64
            && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'.' || b == b'_'), "invalid wire name");
        assert!(ids.insert((event,identifier)) && names.insert((event,name)), "duplicate developer descriptor");
        let surfaces = values[2..].iter().enumerate().fold(0, |bits, (index, flag)| match *flag {
            "0" => bits,
            "1" => bits | (1 << index),
            _ => panic!("developer descriptor flags must be 0 or 1"),
        });
        let entry = Entry { identifier, name, surfaces };
        (if event { &mut events } else { &mut actions }).push(entry);
    }
    assert!(!events.is_empty() && !actions.is_empty(), "incomplete developer style contract");
    (events, actions)
}

fn write_table(code: &mut String, ty: &str, entries: &[Entry<'_>], has_surfaces: bool) {
    writeln!(code, "#[derive(Clone, Copy, Debug, Eq, PartialEq)]\npub enum {ty} {{").unwrap();
    for e in entries { writeln!(code, "    {},", e.identifier).unwrap(); }
    writeln!(code, "}}\nimpl {ty} {{\n    pub const ALL: &'static [Self] = &[").unwrap();
    for e in entries { writeln!(code, "        Self::{},", e.identifier).unwrap(); }
    writeln!(code, "    ];\n    pub fn from_wire(name: &str) -> Option<Self> {{\n        match name {{").unwrap();
    for e in entries { writeln!(code, "            {:?} => Some(Self::{}),", e.name, e.identifier).unwrap(); }
    writeln!(code, "            _ => None,\n        }}\n    }}\n    pub const fn wire(self) -> &'static str {{\n        match self {{").unwrap();
    for e in entries { writeln!(code, "            Self::{} => {:?},", e.identifier, e.name).unwrap(); }
    writeln!(code, "        }}\n    }}").unwrap();
    if has_surfaces {
        writeln!(code, "    pub const fn declared(self, surface: EventSurface) -> bool {{\n        let mask: u8 = match self {{").unwrap();
        for e in entries { writeln!(code, "            Self::{} => {},", e.identifier, e.surfaces).unwrap(); }
        writeln!(code, "        }};\n        surface.in_mask(mask)\n    }}").unwrap();
    }
    writeln!(code, "}}").unwrap();
}

pub fn emit() {
    println!("cargo:rerun-if-changed=../src/developer_events_registry.inc");
    println!("cargo:rerun-if-changed=developer_events_build.rs");
    let contract = include_str!("../src/developer_events_registry.inc");
    let (events, actions) = read_contract(contract);
    let mut code = String::from("#[derive(Clone, Copy, Debug, Eq, PartialEq)]\n#[repr(u8)]\npub enum EventSurface { Settings = 0, CliRead = 1, McpRead = 2, Developer = 3, Webhook = 4 }\nimpl EventSurface { pub const fn in_mask(self, mask: u8) -> bool { mask & (1 << self as u8) != 0 } }\n");
    write_table(&mut code, "EventName", &events, true);
    write_table(&mut code, "DisplayAction", &actions, false);
    let target = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo build directory"));
    fs::write(target.join("developer_event_registry.rs"), code).expect("write developer event contract");
}
