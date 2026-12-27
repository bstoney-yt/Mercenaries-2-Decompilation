//! Clips the scripts play on characters by name (`Human.PlayRawAnimation`).
//!
//! The faction HQs' briefings are cinematics of frames
//! (`WifHq._NextCinematicFrame`), each naming a clip for every actor
//! (`tAnims`: the player, the HQ's starter, `ALL01_Contract_Briefing_Chris`
//! and so on). The game plays the clip once and holds the character in
//! it; the scripts move on when the clip says so: they fade in on its
//! `CinematicStart` event and go to the next frame on the `CinematicEnd`
//! of the actor the frame names (`OnComplete`), or after a time
//! (`OnTime`). What is said is in the clips too: their `vo` events name
//! the voice lines, at the moment they start.
//!
//! Measured over the 258 clips the briefing tables name (`briefclips`
//! example, from samples): all are in the archive, 252 carry
//! `CinematicStart` at 0 s and `CinematicEnd`, 806 `vo` events name lines,
//! and `CameraA`/`CameraB` events (615) cut between two shots, not used
//! here (the log says when they come). The six without events are the
//! hero chair's (one track, played with `Object.PlayAnimation`).
//!
//! Here a clip is bound to the character's skeleton by node name and
//! posed over whatever the character would otherwise play
//! ([`crate::scene::Rig::scripted`]). The scripts put each actor at a
//! hardpoint of the HQ first, and a briefing frame's clip then drives them
//! by its root ([`Scripted::driven`]): each stands, walks and has the
//! camera's bone where the clip was made, off the hardpoint. Any other
//! clip has its root pinned instead. After its end
//! the last frame is held (the scripts' hold flag, read as such: inferred)
//! until the scripts' next clip for that character or the end of their
//! scene (`Player.SetCinematicMode(false)`: inferred, the release is not
//! seen in the data).
//!
//! A person the scripts made but the game has not drawn yet (their model
//! still loading) is in the clip all the same: its events are met on time,
//! so their lines are asked for, and they are posed where the clip has got
//! to once they are drawn (invented: the 360's actor is there when its
//! clip is played).

use std::sync::Arc;

use m2_assets::animation::{ANIMATION_TYPE, Clip};
use m2_engine::anim::{BoundClip, Pose as Posture, Skeleton};
use m2_game::mission::PLAYER;
use m2_game::script_camera::CINEMATIC_BONE;

use crate::scene::{Rig, Scene};

/// A clip a character is held in.
#[derive(Clone, Debug)]
pub struct Scripted {
    pub clip: Arc<BoundClip>,
    /// How far in, seconds.
    pub at: f32,
    /// The clip's root moves the character off its place. From the 360
    /// code: the flag `Human.PlayRawAnimation` (0x82324990) puts in the
    /// animation's parameters reaches the driver (0x82420a00, asked by
    /// 0x824216d8), and 0x824204b8 then gives the root's transform to the
    /// attached actor's place on its hardpoint. That it is the whole
    /// transform, not what it moved since the clip began, is inferred: only
    /// so do the hero's clips, whose roots start metres apart, open on the
    /// same view of the set. Here the body is drawn there and its place in
    /// the game stays the hardpoint (approximated).
    pub driven: bool,
}

impl Scripted {
    /// Their pose now: the root where the clip has it, or pinned so that
    /// they start over their place (invented).
    pub fn pose(&self, skeleton: &Skeleton) -> Posture {
        let clip = &self.clip;
        let mut pose = clip.sample(skeleton, self.at.min(clip.info.duration));
        if !self.driven {
            pose.strip_root_motion(skeleton.root(), clip.info.pin);
        }
        pose
    }
}

/// What a held clip met, for the scripts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Met {
    /// A plain event (`CinematicStart`, `CinematicEnd`).
    Event(String),
    /// A voice line to say (`Chris-Briefing-Contract-All01-72`).
    Line(String),
}

/// A clip's length and events: (seconds, name, a voice line).
#[derive(Clone, Debug, PartialEq)]
pub struct Timing {
    length: f32,
    events: Vec<(f32, String, bool)>,
}

/// What the held clips ask of the game.
pub trait Stage {
    /// The clip named `name`, its camera cuts left out.
    fn timing(&mut self, name: &str) -> Result<Timing, String>;
    /// Whether `guid` is drawn.
    fn drawn(&mut self, guid: u32) -> bool;
    /// Holds `guid`, drawn, in the clip named `name`, `driven` by its
    /// root or not; or why not.
    fn hold(&mut self, guid: u32, name: &str, driven: bool) -> Result<(), String>;
    /// Moves their held pose to `time`; false once they are gone or
    /// someone else has taken it off.
    fn seek(&mut self, guid: u32, time: f32) -> bool;
    /// Lets them go.
    fn let_go(&mut self, guid: u32);
}

/// Whether a play's character is posed in it.
#[derive(Debug, PartialEq, Eq)]
enum Pose {
    Held,
    /// Not drawn yet: the clip's name, to hold them in.
    Waiting(String),
    /// Drawn, but the clip doesn't fit them: its events alone.
    Unposed,
}

/// A clip held on one character.
#[derive(Debug)]
struct Play {
    guid: u32,
    pose: Pose,
    driven: bool,
    time: f32,
    /// Its events in time order: (seconds, name, a voice line).
    events: Vec<(f32, String, bool)>,
    /// The next event not yet met.
    next: usize,
}

impl Play {
    /// The events up to its time not yet met, in order.
    fn due(&mut self) -> Vec<Met> {
        let mut out = Vec::new();
        while let Some((t, name, line)) = self.events.get(self.next) {
            if *t > self.time {
                break;
            }
            out.push(if *line {
                Met::Line(name.clone())
            } else {
                Met::Event(name.clone())
            });
            self.next += 1;
        }
        out
    }
}

/// The clips held, by character.
#[derive(Debug, Default)]
pub struct RawClips {
    plays: Vec<Play>,
    met: Vec<(u32, Met)>,
}

/// The rig of the scripts' character `guid`: the player's, or one of the
/// people the scripts stand ([`crate::npc::People::stand_scripted`]).
fn rig_of(scene: &mut Scene, guid: u32) -> Option<&mut Rig> {
    if guid == PLAYER {
        return scene.player.as_mut()?.model.as_mut().map(|(_, rig)| rig);
    }
    if let Some(n) = scene
        .people
        .npcs
        .iter_mut()
        .find(|n| n.spawn == Some(guid) && n.alive)
    {
        return Some(&mut n.rig);
    }
    // Seated on a prop (the PMC HQ's starter at her desk): posed in her
    // seat.
    scene
        .riders
        .iter_mut()
        .find(|r| r.guid == Some(guid))
        .map(|r| &mut r.rig)
}

/// The clip named `name` bound to `rig`'s skeleton: every track on a
/// bone, else (the heroes' and the people's skeletons differ in a few)
/// most of them.
fn bind(scene: &mut Scene, skeleton: &Skeleton, name: &str) -> Result<BoundClip, String> {
    let hash = m2_assets::name_hash(name);
    let source = scene.source.as_mut().ok_or("no archive")?;
    let bytes = source
        .asset(hash, ANIMATION_TYPE)
        .map_err(|e| format!("not in the archive ({e})"))?;
    let clip = Clip::parse(&bytes).map_err(|e| format!("does not parse ({e})"))?;
    let (found, tracks) = BoundClip::tracks_found(&clip, skeleton);
    BoundClip::bind(hash, clip.clone(), skeleton)
        .or_else(|| BoundClip::bind_family(hash, clip, skeleton))
        .ok_or_else(|| format!("{found} of {tracks} tracks on a bone"))
}

/// How long the clip named `name` runs (seconds), read from the archive
/// whether or not anyone is drawn to play it.
pub fn length(scene: &mut Scene, name: &str) -> Option<f32> {
    let source = scene.source.as_mut()?;
    let bytes = source
        .asset(m2_assets::name_hash(name), ANIMATION_TYPE)
        .ok()?;
    Some(Clip::parse(&bytes).ok()?.header.duration)
}

impl Stage for Scene {
    fn timing(&mut self, name: &str) -> Result<Timing, String> {
        let source = self.source.as_mut().ok_or("no archive")?;
        let bytes = source
            .asset(m2_assets::name_hash(name), ANIMATION_TYPE)
            .map_err(|e| format!("not in the archive ({e})"))?;
        let clip = Clip::parse(&bytes).map_err(|e| format!("does not parse ({e})"))?;
        let mut events: Vec<(f32, String, bool)> = clip
            .events
            .iter()
            .filter(|e| e.category != "camera")
            .map(|e| (e.time, e.name.clone(), e.category == "vo"))
            .collect();
        events.sort_by(|a, b| a.0.total_cmp(&b.0));
        // For the next play test: whether the camera's jumps
        // ([`crate::camera_log`]) come at the clip's cuts.
        let cuts: Vec<String> = clip
            .events
            .iter()
            .filter(|e| e.category == "camera")
            .map(|e| format!("{}@{:.2}", e.name, e.time))
            .collect();
        if !cuts.is_empty() {
            eprintln!("raw-clip: {name}: camera events {}", cuts.join(" "));
        }
        Ok(Timing {
            length: clip.header.duration,
            events,
        })
    }

    fn drawn(&mut self, guid: u32) -> bool {
        rig_of(self, guid).is_some()
    }

    fn hold(&mut self, guid: u32, name: &str, driven: bool) -> Result<(), String> {
        let skeleton = Arc::clone(
            &rig_of(self, guid)
                .ok_or("no such character drawn")?
                .skeleton,
        );
        let bound = bind(self, &skeleton, name)?;
        // For the next play test: the briefings' camera stands on her
        // `Bone_Attach_Root`.
        if guid == PLAYER {
            let has = |nodes: &[u32]| nodes.contains(&CINEMATIC_BONE);
            eprintln!(
                "raw-clip: {name}: her model {} Bone_Attach_Root, the clip {} it",
                if has(&skeleton.name_hashes) {
                    "has"
                } else {
                    "has no"
                },
                if has(&bound.clip.track_nodes) {
                    "moves"
                } else {
                    "does not move"
                }
            );
            // Where the clip as made puts the camera's bone beside her, and
            // whether she is drawn there or pinned.
            let nodes = skeleton.model_matrices(&bound.sample(&skeleton, 0.0));
            let at = |i: Option<usize>| Some(nodes.get(i?)?.w_axis.truncate());
            let camera = skeleton
                .name_hashes
                .iter()
                .position(|&h| h == CINEMATIC_BONE);
            let parent = camera.and_then(|i| skeleton.parents[i]);
            eprintln!(
                "raw-clip: {name}: it starts with the root at {:.2?}, the pelvis at {:.2?}, \
                 Bone_Attach_Root at {:.2?} under node {:08x?}; {}",
                at(Some(skeleton.root())),
                at(skeleton.pelvis()),
                at(camera),
                parent.map(|p| skeleton.name_hashes[p]),
                if driven {
                    "it drives her".to_owned()
                } else {
                    format!("the root is pinned at {:.2}", bound.info.pin)
                }
            );
        }
        let rig = rig_of(self, guid).ok_or("no such character drawn")?;
        rig.scripted = Some(Scripted {
            clip: Arc::new(bound),
            at: 0.0,
            driven,
        });
        Ok(())
    }

    fn seek(&mut self, guid: u32, time: f32) -> bool {
        let Some(held) = rig_of(self, guid).and_then(|r| r.scripted.as_mut()) else {
            return false;
        };
        held.at = time;
        true
    }

    fn let_go(&mut self, guid: u32) {
        if let Some(rig) = rig_of(self, guid) {
            rig.scripted = None;
        }
    }
}

impl RawClips {
    /// Plays clip `name` once on character `guid`, from its start and
    /// `driven` by its root or not ([`Scripted::driven`]): its
    /// length and whether they are drawn in it yet, or why not. One not
    /// drawn is taken only when `person` (a clip on anything else, the HQ
    /// exterior's intercom, meets nothing).
    pub fn start(
        &mut self,
        stage: &mut impl Stage,
        guid: u32,
        name: &str,
        driven: bool,
        person: bool,
    ) -> Result<(f32, bool), String> {
        let drawn = stage.drawn(guid);
        if !drawn && !person {
            return Err("no such character drawn".into());
        }
        let Timing { length, events } = stage.timing(name)?;
        let pose = if drawn {
            stage.hold(guid, name, driven)?;
            Pose::Held
        } else {
            Pose::Waiting(name.to_owned())
        };
        self.plays.retain(|p| p.guid != guid);
        self.plays.push(Play {
            guid,
            pose,
            driven,
            time: 0.0,
            events,
            next: 0,
        });
        Ok((length, drawn))
    }

    /// Moves each held clip on by `dt` seconds, collecting the events it
    /// meets (those at its very start the first tick).
    pub fn tick(&mut self, stage: &mut impl Stage, dt: f32) {
        let mut gone = Vec::new();
        for p in &mut self.plays {
            if let Pose::Waiting(name) = &p.pose
                && stage.drawn(p.guid)
            {
                p.pose = match stage.hold(p.guid, name, p.driven) {
                    Ok(()) => {
                        eprintln!(
                            "raw-clip: {:#x} drawn {:.1} s into {name}: posed in it",
                            p.guid, p.time
                        );
                        Pose::Held
                    }
                    Err(why) => {
                        eprintln!("raw-clip: {:#x} cannot play {name}: {why}", p.guid);
                        Pose::Unposed
                    }
                };
            }
            p.time += dt;
            // Taken off by someone else (a hijack, a death).
            if p.pose == Pose::Held && !stage.seek(p.guid, p.time) {
                gone.push(p.guid);
                continue;
            }
            for met in p.due() {
                self.met.push((p.guid, met));
            }
        }
        self.plays.retain(|p| !gone.contains(&p.guid));
    }

    /// Lets every held character go (the scripts' scene is over).
    pub fn release(&mut self, stage: &mut impl Stage) {
        for p in std::mem::take(&mut self.plays) {
            if p.pose == Pose::Held {
                stage.let_go(p.guid);
            }
        }
    }

    /// The events met since the last call, by character.
    pub fn take_met(&mut self) -> Vec<(u32, Met)> {
        std::mem::take(&mut self.met)
    }

    /// How many characters are held.
    pub fn held(&self) -> usize {
        self.plays.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_clip_meets_its_events_once_in_order() {
        // As ALL01_Contract_Briefing_Chris begins: its start at 0 s, a
        // line at 2 s (camera cuts are left out when the clip starts).
        let mut p = Play {
            guid: 1,
            pose: Pose::Held,
            driven: true,
            time: 0.0,
            events: vec![
                (0.0, "CinematicStart".into(), false),
                (2.0, "Chris-Briefing-Contract-All01-72".into(), true),
                (73.4, "CinematicEnd".into(), false),
            ],
            next: 0,
        };
        p.time = 0.05;
        assert_eq!(p.due(), [Met::Event("CinematicStart".into())]);
        p.time = 1.9;
        assert!(p.due().is_empty());
        p.time = 80.0;
        assert_eq!(
            p.due(),
            [
                Met::Line("Chris-Briefing-Contract-All01-72".into()),
                Met::Event("CinematicEnd".into())
            ]
        );
        // Held past its end: nothing more.
        p.time = 90.0;
        assert!(p.due().is_empty());
    }

    /// A briefing, made up: her clip's root is 2 m off her hardpoint, the
    /// camera's bone beside her. Driven, she and the camera are where the
    /// clip has them, now and as it walks her on; else she is over her
    /// place, the camera carried with her.
    #[test]
    fn a_driven_clip_keeps_its_root_off_her_place() {
        use m2_assets::Transform;
        use m2_assets::animation::Clip;
        use m2_engine::anim::Local;
        use m2_math::glam::{Mat4, Quat, Vec3};
        let rest = |y: f32| Local {
            translation: Vec3::Y * y,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        let skeleton = Skeleton {
            name_hashes: vec![10, 11, CINEMATIC_BONE],
            parents: vec![None, Some(0), Some(0)],
            rest: vec![rest(0.0), rest(1.0), rest(0.0)],
            inverse_bind: vec![Mat4::IDENTITY; 3],
        };
        let at = |x: f32, y: f32, z: f32| {
            let mut t = Transform::default();
            (t.translation.x, t.translation.y, t.translation.z) = (x, y, z);
            t
        };
        let frame = |x: f32| vec![at(x, 0.0, 1.0), at(0.0, 1.0, 0.0), at(3.0, 1.5, 0.0)];
        let tracks = vec![10, 11, CINEMATIC_BONE];
        let clip = Clip::from_frames(1.0, tracks, &[frame(2.0), frame(4.0)]);
        let clip = Arc::new(BoundClip::bind(1, clip, &skeleton).expect("binds"));
        let places = |driven: bool, at: f32| {
            let clip = Arc::clone(&clip);
            let pose = Scripted { clip, at, driven }.pose(&skeleton);
            let nodes = skeleton.model_matrices(&pose);
            [1, 2].map(|i| nodes[i].w_axis.truncate())
        };
        let near = |[body, camera]: [Vec3; 2], b: Vec3, c: Vec3| {
            assert!(body.distance(b) < 1e-3, "{body}");
            assert!(camera.distance(c) < 1e-3, "{camera}");
        };
        let v = Vec3::new;
        near(places(true, 0.0), v(2.0, 1.0, 1.0), v(5.0, 1.5, 1.0));
        near(places(true, 9.0), v(4.0, 1.0, 1.0), v(7.0, 1.5, 1.0));
        near(places(false, 0.0), v(0.0, 1.0, 0.0), v(3.0, 1.5, 0.0));
        near(places(false, 9.0), v(0.0, 1.0, 0.0), v(3.0, 1.5, 0.0));
    }

    /// A stage with no game files: who is drawn, and who is held where.
    #[derive(Default)]
    struct Cast {
        drawn: Vec<u32>,
        held: Vec<(u32, f32)>,
        /// Who was held in a clip that drives them.
        driven: Vec<u32>,
    }

    impl Stage for Cast {
        fn timing(&mut self, _: &str) -> Result<Timing, String> {
            Ok(Timing {
                length: 10.0,
                events: vec![
                    (0.0, "CinematicStart".into(), false),
                    (2.0, "Rubin-Briefing-1".into(), true),
                    (9.0, "CinematicEnd".into(), false),
                ],
            })
        }

        fn drawn(&mut self, guid: u32) -> bool {
            self.drawn.contains(&guid)
        }

        fn hold(&mut self, guid: u32, _: &str, driven: bool) -> Result<(), String> {
            self.held.push((guid, 0.0));
            self.driven.extend(driven.then_some(guid));
            Ok(())
        }

        fn seek(&mut self, guid: u32, time: f32) -> bool {
            let held = self.held.iter_mut().find(|h| h.0 == guid);
            held.map(|h| h.1 = time).is_some()
        }

        fn let_go(&mut self, guid: u32) {
            self.held.retain(|h| h.0 != guid);
        }
    }

    #[test]
    fn a_person_not_yet_drawn_says_their_lines_and_is_posed_when_drawn() {
        let (mut cast, mut raw) = (Cast::default(), RawClips::default());
        assert_eq!(
            raw.start(&mut cast, 7, "Starter", true, true),
            Ok((10.0, false))
        );
        raw.tick(&mut cast, 3.0);
        assert_eq!(
            raw.take_met(),
            [
                (7, Met::Event("CinematicStart".into())),
                (7, Met::Line("Rubin-Briefing-1".into()))
            ]
        );
        // Drawn now: posed where the clip has got to.
        cast.drawn.push(7);
        raw.tick(&mut cast, 1.0);
        assert_eq!(cast.held, [(7, 4.0)]);
        assert_eq!(cast.driven, [7], "by its root, drawn late or not");
        raw.tick(&mut cast, 6.0);
        assert_eq!(raw.take_met(), [(7, Met::Event("CinematicEnd".into()))]);
        raw.release(&mut cast);
        assert!(cast.held.is_empty() && raw.held() == 0);
    }

    #[test]
    fn a_clip_on_no_person_meets_nothing() {
        let (mut cast, mut raw) = (Cast::default(), RawClips::default());
        assert!(raw.start(&mut cast, 7, "Intercom", true, false).is_err());
        raw.tick(&mut cast, 3.0);
        assert!(raw.take_met().is_empty());
    }
}
