//! Her vehicle disguise: driving a faction's vehicle, she passes for one
//! of theirs once its gauge has filled, as the 360 runs it
//! ([`m2_engine::vehicle_disguise`]).
//!
//! From the game's data and scripts:
//! - Disguises work only while the scripts switch them on
//!   (`Player.SetVehicleDisguise`, `MrxMissionFlow.SetVehicleDisguiseEnabled`).
//! - She is disguised as the faction of the vehicle she rides
//!   (`MrxFactionManager.GetPerceivedFaction`: `Object.IsDisguised(her)`,
//!   then the faction of `Vehicle.GetFromRider(her)`), told to the HUD's
//!   gauge as a level from 0 to 100 and whether it holds
//!   (`MrxGuiHudVehicleDisguise.SetDisguiseLevel` clamps to 0..100).
//!
//! From the 360 code (`VehDisguise_Drop` 0x824457F8: the gauge to 0, no
//! filling, a 2 s hold; the minds look again if she was disguised):
//! - Getting in starts the gauge at 0, free to fill (0x82446568); it
//!   fills over the vehicle's `VehicleDisguiseScale` fill time (10 s)
//!   with nobody watching, and drains over its drain time (40 s) while
//!   anyone is ([`Tick::watchers`]: those, civilians apart, whose fresh,
//!   seen record of her is within its radius, 30 m; 0x822DF988). Each of
//!   them remarks on her as they watch ([`Disguise::remarked`]).
//! - It drops getting out, or in a vehicle with no `VehicleDisguiseScale`
//!   (0x824463F0); with a rider aboard who is not a player (0x82446330);
//!   at one press of the horn (player update 0x8242E7A0, the press at
//!   0x8242F010); when the vehicle deals a hit of 1.0 or more, for every
//!   rider: a character's damage handler (0x824203F0) hands 0x82445938
//!   the damage message, whose source (+0x18) is looked up as a vehicle
//!   (kinds 2, 3, 4, 8 and 10) and whose riders all drop theirs, so a
//!   run-over of 1.0 or more ([`crate::npc::VEHICLE_HIT_GIVES_AWAY`]); and
//!   when a
//!   shot is fired from the vehicle, for its driver (0x822FA410). A
//!   player's gunshot heard by a soldier drops it for the players riding
//!   with the shooter (0x822DF5C0): in her vehicle that is a shot from it.
//! - There is no disguise on foot (`Object.IsDisguised` 0x823309B0 reads
//!   only the vehicle's flag).
//!
//! Inferred: that the people the port puts aboard her vehicle
//! ([`crate::npc::People::aboard`]) are the riders 0x82446330 finds; that
//! a soldier's sense of her is the record the 360's minds offer.
//! Unchanged from before (the port's): the HUD and the scripts hear of it
//! only in a faction's vehicle with disguises on.

use m2_engine::vehicle_disguise::{DisguiseEvent, DisguiseScale, VehicleDisguise};

/// Her disguise as it stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Disguise {
    /// The faction she would pass for (by the faction manager's
    /// abbreviation, `All`).
    pub faction: Option<&'static str>,
    /// The 360's disguise block.
    pub block: VehicleDisguise,
    /// The vehicle the disguise is of (scene index).
    vehicle: Option<usize>,
    /// Those on the block's list the scripts have no guid for.
    nameless: std::collections::HashSet<u32>,
}

/// What the disguise hears of a tick.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tick {
    /// Whether the scripts have disguises on.
    pub enabled: bool,
    /// The vehicle she drives (scene index), its faction's abbreviation
    /// (`None` for a civilian's or her own) and its
    /// `VehicleDisguiseScale` (`None`: it disguises nobody).
    pub vehicle: Option<usize>,
    pub faction: Option<&'static str>,
    pub scale: Option<DisguiseScale>,
    /// Horn presses this tick.
    pub honks: u32,
    /// Someone not a player rides with her.
    pub ai_rider: bool,
    /// Her vehicle hit someone for 1.0 or more this tick
    /// ([`crate::npc::VEHICLE_HIT_GIVES_AWAY`]).
    pub hit: bool,
    /// A shot was fired from her vehicle this tick.
    pub fired: bool,
    /// Those who see her this tick: each one's guid and how far off,
    /// metres.
    pub watchers: Vec<(u32, f32)>,
    /// Those of them who go by another number, having no guid
    /// ([`Watching::named`]).
    pub nameless: Vec<u32>,
}

/// One who sees her ([`crate::npc::People::watchers`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Watching {
    /// Their place among the people.
    pub person: usize,
    /// Their guid, or, for one no spawn of the world holds any more (past
    /// their leash, a pursuit's), their own number: the scripts'
    /// `InvestigatorCallback` is not told of those.
    pub who: u32,
    pub named: bool,
    /// How far off, metres.
    pub distance: f32,
}

impl Disguise {
    /// Runs the disguise for `dt` seconds of `t`: what the HUD and the
    /// scripts are told (how much is left and whether it holds, `None`
    /// out of a disguise), and the block's events for the scripts.
    pub fn update(&mut self, t: Tick, dt: f32) -> (Option<(f32, bool)>, Vec<DisguiseEvent>) {
        let (Some(vehicle), Some(faction), true) = (t.vehicle, t.faction, t.enabled) else {
            *self = Self::default();
            return (None, Vec::new());
        };
        let mut out = Vec::new();
        if self.vehicle != Some(vehicle) || self.faction != Some(faction) {
            self.faction = Some(faction);
            self.vehicle = Some(vehicle);
            out.extend(self.block.enter(t.scale, false));
        }
        self.nameless.extend(&t.nameless);
        for &(who, distance) in &t.watchers {
            if distance <= self.block.scale.radius {
                out.extend(self.block.sighted(who, distance));
            }
        }
        let blown = t.honks > 0 || t.hit || t.fired;
        if blown {
            out.extend(self.block.drop_now());
        }
        let disguise_vehicle = t.scale.is_some() && !t.ai_rider;
        out.extend(self.block.tick(dt, disguise_vehicle));
        out.retain(
            |e| !matches!(e, DisguiseEvent::Watcher { who, .. } if self.nameless.contains(who)),
        );
        if blown {
            eprintln!(
                "disguise: given away ({faction}: horn {}, hit {}, shot {})",
                t.honks, t.hit, t.fired
            );
        }
        (Some((self.block.level, self.block.disguised)), out)
    }

    /// Who of `people` watches her this tick, put down in `t`; each
    /// remarks on her, `vehicle` the words true of what she drives
    /// (0x822DF988). Nobody does out of a faction's vehicle. To be called
    /// before this tick's [`update`](Self::update): the 360 steps the minds
    /// before the gauge.
    pub fn watch(&self, people: &mut crate::npc::People, t: &mut Tick, vehicle: &[u32]) {
        if t.vehicle.is_none() || t.faction.is_none() {
            return;
        }
        let watchers = people.watchers(t.scale.unwrap_or_default().radius);
        if let Some(seen) = self.remarked(t.enabled, t.vehicle, t.faction) {
            people.remark_watched(&watchers, seen, vehicle);
        }
        t.watchers = watchers.iter().map(|w| (w.who, w.distance)).collect();
        t.nameless = (watchers.iter())
            .filter(|w| !w.named)
            .map(|w| w.who)
            .collect();
    }

    /// What those who watch her in `vehicle` of `faction` remark on, as the
    /// gauge stood when they last looked
    /// ([`m2_engine::ai_sense::outcome`], 0x822DF988).
    fn remarked(
        &self,
        enabled: bool,
        vehicle: Option<usize>,
        faction: Option<&'static str>,
    ) -> Option<m2_engine::ai_sense::SeenOutcome> {
        let same = vehicle.is_some() && (vehicle, faction) == (self.vehicle, self.faction);
        // The list takes whoever offers themselves, full or not
        // (0x82445EC8 never says no).
        m2_engine::ai_sense::outcome(same, enabled, self.block.disguised, self.block.since_ended)
    }

    /// The faction she passes for now, if the disguise holds.
    pub fn holds(&self) -> Option<&'static str> {
        self.faction.filter(|_| self.block.disguised)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tick(faction: Option<&'static str>) -> Tick {
        Tick {
            enabled: true,
            vehicle: Some(3),
            faction,
            scale: Some(DisguiseScale::default()),
            ..Tick::default()
        }
    }

    // One the scripts have no guid for wears it down like the rest, and
    // their callback hears of the others only.
    #[test]
    fn one_without_a_guid_wears_it_down_untold() {
        for named in [true, false] {
            let mut d = Disguise::default();
            run(&mut d, &tick(Some("Vza")), 10.5);
            let near = Tick {
                watchers: vec![(7, 20.0)],
                nameless: if named { Vec::new() } else { vec![7] },
                ..tick(Some("Vza"))
            };
            let (_, came) = d.update(near.clone(), 1.0 / 60.0);
            let told = |events: &[DisguiseEvent]| {
                (events.iter()).any(|e| matches!(e, DisguiseEvent::Watcher { .. }))
            };
            assert_eq!(told(&came), named);
            run(&mut d, &near, 4.0);
            assert!(d.block.level < 91.0, "{}", d.block.level);
            let mut went = Vec::new();
            for _ in 0..240 {
                went.extend(d.update(tick(Some("Vza")), 1.0 / 60.0).1);
            }
            assert_eq!(told(&went), named);
        }
    }

    // 0x822DF988: while she is disguised those who watch ask who she is;
    // for 5 s after it wore off they remark on that; not before she was
    // ever disguised, nor after her horn gave her away, nor with the
    // scripts' switch off.
    #[test]
    fn what_a_watcher_remarks_on_goes_by_how_the_disguise_stands() {
        use m2_engine::ai_sense::SeenOutcome::{SeenThroughDisguise, SeenUndisguised};
        let vza = Some("Vza");
        let said = |d: &Disguise| d.remarked(true, Some(3), vza);
        let mut d = Disguise::default();
        assert_eq!(said(&d), None, "not in it yet");
        run(&mut d, &tick(vza), 5.0);
        assert_eq!(said(&d), None, "the gauge still filling");
        run(&mut d, &tick(vza), 5.5);
        assert_eq!(said(&d), Some(SeenThroughDisguise));
        assert_eq!(d.remarked(true, Some(4), vza), None, "another vehicle");
        let mut horn = d.clone();
        let honk = Tick {
            honks: 1,
            ..tick(vza)
        };
        horn.update(honk, 1.0 / 60.0);
        assert_eq!(said(&horn), None, "her horn gave her away");
        let near = Tick {
            watchers: vec![(7, 20.0)],
            ..tick(vza)
        };
        while d.holds().is_some() {
            d.update(near.clone(), 1.0 / 60.0);
        }
        assert_eq!(said(&d), Some(SeenUndisguised));
        run(&mut d, &near, 4.8);
        assert_eq!(said(&d), Some(SeenUndisguised));
        run(&mut d, &near, 0.4);
        assert_eq!(said(&d), None, "over 5 s on");
    }

    fn run(d: &mut Disguise, t: &Tick, seconds: f32) -> Option<(f32, bool)> {
        let mut last = None;
        for _ in 0..(seconds * 60.0).round() as usize {
            last = d.update(t.clone(), 1.0 / 60.0).0;
        }
        last
    }

    #[test]
    fn unwatched_the_gauge_fills_in_ten_seconds() {
        let mut d = Disguise::default();
        let t = tick(Some("All"));
        let (level, held) = run(&mut d, &t, 9.9).unwrap();
        assert!(!held && level > 98.0 && level < 100.0, "{level}");
        assert_eq!(d.holds(), None);
        assert_eq!(run(&mut d, &t, 0.2), Some((100.0, true)));
        assert_eq!(d.holds(), Some("All"));
        // Out of it (or in a civilian's, or with disguises off): none.
        assert_eq!(d.update(Tick::default(), 0.1).0, None);
        assert_eq!(d.holds(), None);
        assert_eq!(d.update(tick(None), 0.1).0, None);
    }

    #[test]
    fn one_horn_press_hit_or_shot_drops_it_the_same_frame() {
        for blow in [
            Tick {
                honks: 1,
                ..tick(Some("Chi"))
            },
            Tick {
                hit: true,
                ..tick(Some("Chi"))
            },
            Tick {
                fired: true,
                ..tick(Some("Chi"))
            },
            Tick {
                ai_rider: true,
                ..tick(Some("Chi"))
            },
        ] {
            let mut d = Disguise::default();
            run(&mut d, &tick(Some("Chi")), 10.5);
            assert_eq!(d.holds(), Some("Chi"));
            let (state, events) = d.update(blow.clone(), 1.0 / 60.0);
            assert_eq!(state, Some((0.0, false)), "{blow:?}");
            assert!(events.contains(&DisguiseEvent::Changed(false)));
            // A 2 s hold, then it fills again from 0 over 10 s.
            run(&mut d, &tick(Some("Chi")), 1.9);
            assert_eq!(d.block.level, 0.0);
            run(&mut d, &tick(Some("Chi")), 10.2);
            assert!(d.block.level > 90.0, "{}", d.block.level);
        }
    }

    /// A honk is heard at a faction gate for `HONK_HEARD` seconds, and the
    /// disguise it drops is not back within them: she can't have both.
    #[test]
    fn a_disguise_a_honk_drops_is_not_back_while_a_gate_hears_it() {
        let mut d = Disguise::default();
        run(&mut d, &tick(Some("Vza")), 10.5);
        assert_eq!(d.holds(), Some("Vza"));
        let honk = Tick {
            honks: 1,
            ..tick(Some("Vza"))
        };
        d.update(honk, 1.0 / 60.0);
        let steps = (m2_game::api::HONK_HEARD * 60.0).ceil() as usize;
        for _ in 0..steps {
            assert_eq!(d.holds(), None);
            d.update(tick(Some("Vza")), 1.0 / 60.0);
        }
        assert_eq!(d.holds(), None);
    }

    #[test]
    fn someone_watching_within_the_radius_drains_it_over_forty_seconds() {
        let mut d = Disguise::default();
        run(&mut d, &tick(Some("Gur")), 10.5);
        let near = Tick {
            watchers: vec![(7, 20.0)],
            ..tick(Some("Gur"))
        };
        let (level, held) = run(&mut d, &near, 20.0).unwrap();
        assert!(held && (level - 50.0).abs() < 1.0, "{level}");
        // One past its radius doesn't count.
        let far = Tick {
            watchers: vec![(8, 31.0)],
            ..tick(Some("Gur"))
        };
        let mut e = Disguise::default();
        assert_eq!(run(&mut e, &far, 10.5), Some((100.0, true)));
    }

    #[test]
    fn a_vehicle_with_no_disguise_scale_disguises_nobody() {
        let mut d = Disguise::default();
        let t = Tick {
            scale: None,
            ..tick(Some("Vza"))
        };
        assert_eq!(run(&mut d, &t, 15.0), Some((0.0, false)));
    }
}
