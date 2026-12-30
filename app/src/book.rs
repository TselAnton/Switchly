use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use switchly_rules::{display::Tile, layout::join};
#[derive(Clone, Serialize, Deserialize, Default)]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub tiles: Vec<Tile>,
    pub keep: bool,
    #[serde(default)]
    pub keys: Vec<String>,
    #[serde(default)]
    pub order: Vec<String>,
    #[serde(default)]
    pub numbers: Vec<u32>,
}
#[derive(Clone, Serialize, Deserialize, Default)]
pub struct Book {
    pub active: Option<String>,
    pub presets: Vec<Preset>,
}
impl Book {
    pub fn current(&self) -> Option<&Preset> {
        self.presets
            .iter()
            .find(|p| Some(&p.id) == self.active.as_ref())
    }
    pub fn select(&mut self, id: &str) -> Result<()> {
        ensure!(self.presets.iter().any(|p| p.id == id), "Пресет не найден");
        self.active = Some(id.into());
        Ok(())
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.presets.is_empty() && self.active.is_none() || self.current().is_some(),
            "Выбор пресета повреждён"
        );
        let mut shortcuts = std::collections::BTreeSet::new();
        for (n, p) in self.presets.iter().enumerate() {
            if let Some(key) = hotkey(&p.keys)? {
                ensure!(shortcuts.insert(key), "Сочетание уже занято")
            }
            ensure!(
                !self.presets[..n]
                    .iter()
                    .any(|q| normalized(&q.name) == normalized(&p.name)),
                "Это название уже занято"
            );
            ensure!(
                !p.id.is_empty()
                    && !p.name.trim().is_empty()
                    && !self.presets[..n].iter().any(|q| q.id == p.id)
            );
            ensure!(
                !p.tiles.is_empty() && p.tiles.len() <= 128,
                "Выберите экраны"
            );
            let mut copy = p.tiles.clone();
            for (i, t) in copy.iter().enumerate() {
                ensure!(
                    t.native.valid()
                        && t.area.valid()
                        && t.native.w == t.area.w
                        && t.native.h == t.area.h
                        && copy[..i].iter().all(|s| s.peer != t.peer || s.id != t.id),
                    "Неверный экран"
                );
            }
            join(&mut copy);
            ensure!(copy == p.tiles, "Проверьте стыковку экранов");
        }
        Ok(())
    }
    pub fn commit(&mut self, next: Self, save: impl FnOnce(&Self) -> Result<()>) -> Result<()> {
        next.validate()?;
        save(&next)?;
        *self = next;
        Ok(())
    }
}

pub fn normalized(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    name.trim().nfc().collect::<String>().to_lowercase()
}
pub fn hotkey(keys: &[String]) -> Result<Option<(u32, u32)>> {
    let Some((last, mods)) = keys.split_last() else {
        return Ok(None);
    };
    let mut mask = 0;
    for m in mods {
        mask |= match m.as_str() {
            "Ctrl" => 2,
            "Alt" => 1,
            "Shift" => 4,
            _ => anyhow::bail!("Неверный модификатор"),
        };
    }
    let code = match last.as_str() {
        k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => {
            k.as_bytes()[0].to_ascii_uppercase() as u32
        }
        "Space" => 32,
        "ArrowLeft" => 37,
        "ArrowUp" => 38,
        "ArrowRight" => 39,
        "ArrowDown" => 40,
        k if k.starts_with('F') => {
            let n: u32 = k[1..].parse()?;
            ensure!((1..=24).contains(&n));
            111 + n
        }
        _ => anyhow::bail!("Используйте букву, цифру, стрелку, пробел или F1–F24"),
    };
    ensure!(mask != 0 || code >= 112, "Добавьте Ctrl, Alt или Shift");
    Ok(Some((mask, code)))
}
