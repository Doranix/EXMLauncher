//! Компактний бінарний парсер Minecraft NBT (`level.dat` і `servers.dat`) на базі `flate2`.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

use flate2::read::GzDecoder;

/// Прочитана інформація зі збереженого світу (`saves/<folder>/level.dat`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LevelDatInfo {
    pub level_name: Option<String>,
    pub game_mode: Option<String>,
    pub hardcore: bool,
    pub last_played_ms: Option<i64>,
    pub version_name: Option<String>,
}

/// Прочитаний запис із `servers.dat`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSavedServer {
    pub name: String,
    pub ip: String,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
enum Nbt {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<i8>),
    String(String),
    List(Vec<Nbt>),
    Compound(HashMap<String, Nbt>),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

impl Nbt {
    fn as_compound(&self) -> Option<&HashMap<String, Nbt>> {
        match self {
            Self::Compound(m) => Some(m),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            _ => None,
        }
    }

    fn as_int(&self) -> Option<i32> {
        match self {
            Self::Int(v) => Some(*v),
            Self::Byte(v) => Some(i32::from(*v)),
            Self::Short(v) => Some(i32::from(*v)),
            _ => None,
        }
    }

    fn as_long(&self) -> Option<i64> {
        match self {
            Self::Long(v) => Some(*v),
            Self::Int(v) => Some(i64::from(*v)),
            _ => None,
        }
    }

    fn as_list(&self) -> Option<&[Nbt]> {
        match self {
            Self::List(v) => Some(v),
            _ => None,
        }
    }
}

/// Читає `level.dat` (gzip або сирий NBT) і повертає метадані світу.
pub fn read_level_dat(path: &Path) -> Option<LevelDatInfo> {
    let raw = std::fs::read(path).ok()?;
    let bytes = maybe_gunzip(&raw)?;
    let root = parse_root_nbt(&bytes)?;
    let data = root.as_compound()?.get("Data")?.as_compound()?;

    let level_name = data
        .get("LevelName")
        .and_then(Nbt::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let hardcore = data.get("hardcore").and_then(Nbt::as_int).unwrap_or(0) != 0;
    let game_mode = data.get("GameType").and_then(Nbt::as_int).map(|gt| {
        if hardcore {
            "Хардкор".to_owned()
        } else {
            match gt {
                0 => "Виживання".to_owned(),
                1 => "Творчий".to_owned(),
                2 => "Пригоди".to_owned(),
                3 => "Спостерігач".to_owned(),
                _ => format!("Режим {gt}"),
            }
        }
    });
    let last_played_ms = data.get("LastPlayed").and_then(Nbt::as_long);
    let version_name = data
        .get("Version")
        .and_then(Nbt::as_compound)
        .and_then(|v| v.get("Name"))
        .and_then(Nbt::as_str)
        .map(str::to_owned);

    Some(LevelDatInfo {
        level_name,
        game_mode,
        hardcore,
        last_played_ms,
        version_name,
    })
}

/// Читає `servers.dat` (некомпресований NBT) і повертає список збережених серверів.
pub fn read_servers_dat(path: &Path) -> Vec<ParsedSavedServer> {
    let Ok(raw) = std::fs::read(path) else {
        return Vec::new();
    };
    let Some(bytes) = maybe_gunzip(&raw) else {
        return Vec::new();
    };
    let Some(root) = parse_root_nbt(&bytes) else {
        return Vec::new();
    };
    let Some(list) = root
        .as_compound()
        .and_then(|c| c.get("servers"))
        .and_then(Nbt::as_list)
    else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for item in list {
        if let Some(m) = item.as_compound()
            && let Some(ip) = m.get("ip").and_then(Nbt::as_str)
            && !ip.trim().is_empty()
        {
            let name = m
                .get("name")
                .and_then(Nbt::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(ip)
                .to_owned();
            out.push(ParsedSavedServer {
                name,
                ip: ip.trim().to_owned(),
            });
        }
    }
    out
}

fn maybe_gunzip(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.len() >= 2 && raw[0] == 0x1F && raw[1] == 0x8B {
        let mut dec = GzDecoder::new(raw);
        let mut out = Vec::new();
        dec.read_to_end(&mut out).ok()?;
        Some(out)
    } else {
        Some(raw.to_vec())
    }
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn read_bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        if end > self.data.len() {
            return None;
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Some(slice)
    }

    fn read_u8(&mut self) -> Option<u8> {
        Some(self.read_bytes(1)?[0])
    }

    fn read_i16(&mut self) -> Option<i16> {
        Some(i16::from_be_bytes(self.read_bytes(2)?.try_into().ok()?))
    }

    fn read_u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.read_bytes(2)?.try_into().ok()?))
    }

    fn read_i32(&mut self) -> Option<i32> {
        Some(i32::from_be_bytes(self.read_bytes(4)?.try_into().ok()?))
    }

    fn read_i64(&mut self) -> Option<i64> {
        Some(i64::from_be_bytes(self.read_bytes(8)?.try_into().ok()?))
    }

    fn read_f32(&mut self) -> Option<f32> {
        Some(f32::from_be_bytes(self.read_bytes(4)?.try_into().ok()?))
    }

    fn read_f64(&mut self) -> Option<f64> {
        Some(f64::from_be_bytes(self.read_bytes(8)?.try_into().ok()?))
    }

    fn read_string(&mut self) -> Option<String> {
        let len = usize::from(self.read_u16()?);
        let bytes = self.read_bytes(len)?;
        Some(String::from_utf8_lossy(bytes).into_owned())
    }
}

fn parse_root_nbt(bytes: &[u8]) -> Option<Nbt> {
    let mut cur = Cursor::new(bytes);
    let tag = cur.read_u8()?;
    if tag != 10 {
        return None;
    }
    let _root_name = cur.read_string()?;
    parse_payload(&mut cur, 10, 0)
}

fn parse_payload(cur: &mut Cursor<'_>, tag: u8, depth: usize) -> Option<Nbt> {
    if depth > 64 {
        return None;
    }
    match tag {
        1 => Some(Nbt::Byte(cur.read_u8()? as i8)),
        2 => Some(Nbt::Short(cur.read_i16()?)),
        3 => Some(Nbt::Int(cur.read_i32()?)),
        4 => Some(Nbt::Long(cur.read_i64()?)),
        5 => Some(Nbt::Float(cur.read_f32()?)),
        6 => Some(Nbt::Double(cur.read_f64()?)),
        7 => {
            let len = usize::try_from(cur.read_i32()?).ok()?;
            let bytes = cur.read_bytes(len)?;
            Some(Nbt::ByteArray(bytes.iter().map(|&b| b as i8).collect()))
        }
        8 => Some(Nbt::String(cur.read_string()?)),
        9 => {
            let elem_tag = cur.read_u8()?;
            let len = usize::try_from(cur.read_i32()?).ok()?;
            if len > 100_000 {
                return None;
            }
            let mut items = Vec::with_capacity(len.min(256));
            for _ in 0..len {
                items.push(parse_payload(cur, elem_tag, depth + 1)?);
            }
            Some(Nbt::List(items))
        }
        10 => {
            let mut map = HashMap::new();
            loop {
                let child_tag = cur.read_u8()?;
                if child_tag == 0 {
                    break;
                }
                let name = cur.read_string()?;
                let val = parse_payload(cur, child_tag, depth + 1)?;
                map.insert(name, val);
            }
            Some(Nbt::Compound(map))
        }
        11 => {
            let len = usize::try_from(cur.read_i32()?).ok()?;
            if len > 100_000 {
                return None;
            }
            let mut out = Vec::with_capacity(len.min(256));
            for _ in 0..len {
                out.push(cur.read_i32()?);
            }
            Some(Nbt::IntArray(out))
        }
        12 => {
            let len = usize::try_from(cur.read_i32()?).ok()?;
            if len > 100_000 {
                return None;
            }
            let mut out = Vec::with_capacity(len.min(256));
            for _ in 0..len {
                out.push(cur.read_i64()?);
            }
            Some(Nbt::LongArray(out))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;
    use uuid::Uuid;

    fn write_str(buf: &mut Vec<u8>, s: &str) {
        buf.extend_from_slice(&(s.len() as u16).to_be_bytes());
        buf.extend_from_slice(s.as_bytes());
    }

    #[test]
    fn parses_gzipped_level_dat_and_servers_dat() {
        let dir = std::env::temp_dir().join(format!("exm_nbt_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // Synthetic level.dat: Compound("") -> Compound("Data") -> LevelName, GameType, LastPlayed
        let mut raw = Vec::new();
        raw.push(10);
        write_str(&mut raw, "");
        raw.push(10);
        write_str(&mut raw, "Data");
        raw.push(8);
        write_str(&mut raw, "LevelName");
        write_str(&mut raw, "Мій Світ");
        raw.push(3);
        write_str(&mut raw, "GameType");
        raw.extend_from_slice(&0i32.to_be_bytes());
        raw.push(4);
        write_str(&mut raw, "LastPlayed");
        raw.extend_from_slice(&1_700_000_000_000i64.to_be_bytes());
        raw.push(0); // end Data
        raw.push(0); // end root

        let level_path = dir.join("level.dat");
        {
            let mut gz = GzEncoder::new(Vec::new(), Compression::default());
            gz.write_all(&raw).unwrap();
            std::fs::write(&level_path, gz.finish().unwrap()).unwrap();
        }

        let info = read_level_dat(&level_path).expect("level.dat");
        assert_eq!(info.level_name.as_deref(), Some("Мій Світ"));
        assert_eq!(info.game_mode.as_deref(), Some("Виживання"));
        assert_eq!(info.last_played_ms, Some(1_700_000_000_000));

        // Synthetic servers.dat
        let mut srv = Vec::new();
        srv.push(10);
        write_str(&mut srv, "");
        srv.push(9);
        write_str(&mut srv, "servers");
        srv.push(10); // list of compounds
        srv.extend_from_slice(&1i32.to_be_bytes());
        srv.push(8);
        write_str(&mut srv, "name");
        write_str(&mut srv, "EXM SMP");
        srv.push(8);
        write_str(&mut srv, "ip");
        write_str(&mut srv, "play.example.com:25565");
        srv.push(0); // end element
        srv.push(0); // end root

        let srv_path = dir.join("servers.dat");
        std::fs::write(&srv_path, &srv).unwrap();
        let servers = read_servers_dat(&srv_path);
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].name, "EXM SMP");
        assert_eq!(servers[0].ip, "play.example.com:25565");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
