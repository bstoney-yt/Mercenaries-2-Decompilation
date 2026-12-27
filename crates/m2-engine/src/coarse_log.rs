//! Names what is drawn below its finest level close to the player, for
//! play reports of blurry buildings, rubble and signs (#1754). It only
//! looks: nothing here changes what is read or drawn.
//!
//! **From the 360 code** ([`docs/fidelity/streaming.md`](../../../docs/fidelity/streaming.md)):
//! an object within its template's `Q0Distance` (20 m by default) plus its
//! model's radius has its model, and the model's textures, at level 0, the
//! finest. So what is close and below its finest is worth a line.
//!
//! **Invented:** "close" is [`CLOSE`] from the bounding sphere of the model,
//! or of its nearest piece drawn, for every template; how often it looks; one
//! line for each model and texture a run.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use crate::model::{GpuModel, MaterialCache};
use crate::sign_log;

/// How near its bounding sphere counts as close, metres: the
/// default `Q0Distance`.
pub const CLOSE: f32 = crate::read_order::Q_DISTANCES[0];

/// How often it looks. What is below its finest twice in a row is named,
/// so a level still being read as the player walks up is not.
const EVERY: Duration = Duration::from_secs(2);

/// A model's geometry (`texture` none) or one texture it draws with, below
/// its finest.
#[derive(Clone, Debug, PartialEq)]
pub struct Coarse {
    /// `None` for ground scatter, whose models are not kept.
    pub model: Option<u32>,
    pub texture: Option<u32>,
    /// Not below its finest: a sign's layers left out ([`crate::sign_log`]).
    pub sign: bool,
    pub line: String,
}

/// What `materials` holds of texture `hash`, when that is smaller than the
/// texture's own largest mip: its size, the level it was read at and who
/// asks for which.
fn coarse_texture(materials: &MaterialCache, hash: u32) -> Option<String> {
    let t = materials.uploaded(hash)?;
    if t.size.0 >= t.finest.0 && t.size.1 >= t.finest.1 {
        return None;
    }
    let read = materials.texture_level(hash).unwrap_or(0);
    let wanted = match materials.wanted_level(hash) {
        Some(l) => format!("level {l}"),
        None => "no level".into(),
    };
    Some(format!(
        "texture {hash:08x} is {}x{} of {}x{}, read at level {read}, {wanted} asked for",
        t.size.0, t.size.1, t.finest.0, t.finest.1
    ))
}

/// What of `model`, drawn by `owner` (who, where and at what level), is
/// below its finest; and, where `template`, the name of its owner's template,
/// is a sign's, what it is drawn without ([`crate::sign_log`]).
pub fn of_model(
    owner: &str,
    template: Option<&str>,
    model: &GpuModel,
    materials: &MaterialCache,
) -> Vec<Coarse> {
    let mut out = Vec::new();
    if let Some(line) = template.and_then(|t| sign_log::line(owner, t, model)) {
        out.push(Coarse {
            model: Some(model.hash),
            texture: None,
            sign: true,
            line,
        });
    }
    let (drawn, finest) = model.lods;
    if drawn > finest {
        out.push(Coarse {
            model: Some(model.hash),
            texture: None,
            sign: false,
            line: format!(
                "coarse: {owner}, model {:08x}: geometry is LOD {drawn}, finest {finest}",
                model.hash
            ),
        });
    }
    let owner = format!("{owner}, model {:08x}", model.hash);
    let textures = (model.material_ids().iter()).flat_map(|&m| materials.material_textures_held(m));
    out.extend(of_textures(&owner, Some(model.hash), textures, materials));
    out
}

/// Those of `textures`, drawn by `owner`, that are below their finest.
pub fn of_textures<'a>(
    owner: &str,
    model: Option<u32>,
    textures: impl IntoIterator<Item = &'a u32>,
    materials: &MaterialCache,
) -> Vec<Coarse> {
    let mut seen = HashSet::new();
    (textures.into_iter().copied())
        .filter(|&t| seen.insert(t))
        .filter_map(|t| {
            Some(Coarse {
                model,
                texture: Some(t),
                sign: false,
                line: format!("coarse: {owner}: {}", coarse_texture(materials, t)?),
            })
        })
        .collect()
}

/// A [`Coarse`]'s model and texture, and whether it is of a sign's layers.
type Key = (Option<u32>, Option<u32>, bool);

/// What has been named, and what was below its finest at the last look.
#[derive(Debug, Default)]
pub struct CoarseLog {
    looked: Option<Instant>,
    last: HashSet<Key>,
    named: HashSet<Key>,
}

impl CoarseLog {
    /// Whether it is time to look again.
    pub fn due(&mut self, now: Instant) -> bool {
        let due = (self.looked).is_none_or(|t| now.duration_since(t) >= EVERY);
        if due {
            self.looked = Some(now);
        }
        due
    }

    /// The lines to log of `found`: what was found at the last look too
    /// and is not named yet.
    pub fn lines(&mut self, found: Vec<Coarse>) -> Vec<String> {
        let mut now = HashSet::new();
        let mut out = Vec::new();
        for c in found {
            let key = (c.model, c.texture, c.sign);
            if now.insert(key) && self.last.contains(&key) && self.named.insert(key) {
                out.push(c.line);
            }
        }
        self.last = now;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_stays_coarse_is_named_once() {
        let of = |model: u32, texture| Coarse {
            model: Some(model),
            texture,
            sign: false,
            line: format!("{model} {texture:?}"),
        };
        let mut log = CoarseLog::default();
        // At the first look its finer level may still be on its way.
        assert!(log.lines(vec![of(1, Some(7)), of(2, None)]).is_empty());
        // Model 2 came in; two objects draw model 1: one line.
        let still = vec![of(1, Some(7)), of(1, Some(7))];
        assert_eq!(log.lines(still.clone()), ["1 Some(7)"]);
        assert!(log.lines(still).is_empty());
        // Below its finest again, it is waited for afresh.
        assert!(log.lines(vec![of(2, None)]).is_empty());
        assert_eq!(log.lines(vec![of(2, None)]), ["2 None"]);
    }

    #[test]
    fn it_looks_every_two_seconds() {
        let mut log = CoarseLog::default();
        let start = Instant::now();
        assert!(log.due(start));
        assert!(!log.due(start + Duration::from_millis(1900)));
        assert!(log.due(start + Duration::from_secs(2)));
    }
}
