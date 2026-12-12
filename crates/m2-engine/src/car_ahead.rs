//! How a road driver who is not a soldier reacts to a car close ahead in
//! its lane: the 360's `RoadDriver_ReactToCarAhead` (0x822AB820), run by
//! `TaskCarDriveRoads` (0x822ABD60) before the traffic driver each think.
//! While a reaction runs, it drives the car instead of the traffic driver.
//!
//! From the 360 code:
//! - **The gate** ([`reacts`]): the mind's +0x70E bit 0x2, set by the
//!   mind's set-up (0x822BDAD0) when its object has no soldier record
//!   (store 0x83654DCC). Soldiers at the wheel never react so.
//! - **Measuring** ([`measure`], `RoadDriver_MeasureCarAhead` 0x822AB0B0):
//!   the nearest car ahead in its lane (0x822B8710) within 50 m
//!   (0x820B7FB8) and 8 m of height (0x820CA19C); the closing speed (its
//!   own speed plus the other's); nothing under 0.0001 (0x820B7A44); the
//!   time to reach it, the gap over the closing speed; how square on the
//!   two are (the direction to it against its own heading); its side
//!   offset from its road's line; and whether the thing ahead has no
//!   vehicle class (0x82255118).
//! - **Choosing** ([`choose`], `RoadDriver_ChooseReaction` 0x822AB710):
//!   nothing while the time is over 2 s (0x820C77A4); else one roll
//!   picks, in order: 2 with no vehicle class; 7 over 1.8 s (the double
//!   at 0x820F9250, first misread as the float 1.975)
//!   and under 0.75 (0x820CAF1C); 3 within 0.5 m (0x820D9EDC) of the line
//!   and under 0.25 (0x820DABDC); 5 within 1 m (0x820BAEE8) and under 0.4
//!   (0x820C7734); else 4.
//! - **The reactions** ([`ReactState::step`]), each think while there is
//!   still a car ahead (with none, the reaction and its count clear):
//!   1 stop and brake; 2 creep on at 4 m/s (0x820B7B6C) when under 5 m/s
//!   (0x820BAF84), more than 2 s and 7 m (0x820D329C) away, else stop and
//!   brake under 5 s or under 2 m/s, else drive on; 3 handbrake, full
//!   lock -1, speed 0; 4 a count `n` of 1 to 15 rolled once, then square
//!   on (over 0.997, 0x820F96C4) and under `2 - 0.1 n` s it turns into 3
//!   (side under -0.5, 0x820F8ACC) or 5, else from 0.1 s (0x820BB468) it
//!   aims 3 m (0x820C7A20) to the side it is on at 15 m/s (0x820B7B44),
//!   else asks 1 m/s; 5 from 1 s on at 15 m/s, else full lock -1, speed
//!   0, braking 1 (0x822D3148), and past -1.25 m (0x820F963C) to the side
//!   it turns into 6; 6 full lock +1, handbrake, speed 1; 7 full lock
//!   left and right in turn, one think each, and after five it turns
//!   into 4.
//!
//! Inferred: the "other's speed" in the closing speed is its speed toward
//! this car (the 360 adds the registry's speed of it); the side's sign is
//! right of the way it drives. The driver animations each reaction starts
//! (0xC48AF6BE, 0xC1FC72DA, 0xE88767E7, blend 200) are not played: the
//! port has no driver body clips for them.

/// Nothing further ahead than this is measured, metres (0x820B7FB8).
pub const REACH: f32 = 50.0;
/// Nor more than this above or below, metres (0x820CA19C).
pub const HEIGHT: f32 = 8.0;
/// No reaction is chosen while the time to reach it is over this, seconds
/// (0x820C77A4).
pub const WITHIN: f32 = 2.0;
/// Its cruise speed while swerving or holding on, m/s (0x820B7B44).
pub const SWERVE_SPEED: f32 = 15.0;
/// How far to the side a swerve aims, metres (0x820C7A20).
pub const SWERVE_SIDE: f32 = 3.0;
/// The creep speed, m/s (0x820B7B6C).
pub const CREEP_SPEED: f32 = 4.0;

/// Whether a driver reacts to cars ahead at all: only one who is not a
/// soldier (the 360's +0x70E bit 0x2).
pub fn reacts(soldier: bool) -> bool {
    !soldier
}

/// A car ahead as measured.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measure {
    /// Gap to it, metres.
    pub gap: f32,
    /// Its own speed, m/s.
    pub speed: f32,
    /// Seconds until it reaches it.
    pub time: f32,
    /// The direction to it against its own heading (1 square on).
    pub square: f32,
    /// Its own offset from its road's line, metres, right positive.
    pub side: f32,
    /// The thing ahead has no vehicle class.
    pub no_class: bool,
}

/// Measures a car ahead `gap` metres off and `rise` metres up, with its
/// own `speed`, the other's speed toward it `toward`, `square` and `side`
/// as in [`Measure`]: `None` past reach or height, or when they are not
/// closing.
pub fn measure(
    gap: f32,
    rise: f32,
    speed: f32,
    toward: f32,
    square: f32,
    side: f32,
    no_class: bool,
) -> Option<Measure> {
    if gap > REACH || rise.abs() > HEIGHT {
        return None;
    }
    let closing = speed + toward;
    if closing < 1.0e-4 {
        return None;
    }
    Some(Measure {
        gap,
        speed,
        time: gap / closing,
        square,
        side,
        no_class,
    })
}

/// Over this long to reach the car ahead, a roll under 0.75 picks
/// reaction 7, seconds (the double 1.8 at 0x820F9250, loaded with `lfd`).
pub const LONG: f32 = 1.8;

/// Picks a reaction for `m` with a roll `r` (0..1); `None` while it is
/// more than [`WITHIN`] away.
pub fn choose(m: &Measure, r: f32) -> Option<u8> {
    if m.time > WITHIN {
        return None;
    }
    let side = m.side.abs();
    Some(if m.no_class {
        2
    } else if m.time > LONG && r < 0.75 {
        7
    } else if side < 0.5 && r < 0.25 {
        3
    } else if side < 1.0 && r < 0.4 {
        5
    } else {
        4
    })
}

/// What a reaction asks of the car this think.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Order {
    /// Drive on along its road at `speed` (its own when `None`), aiming
    /// `side` metres to the side of its point.
    Drive { speed: Option<f32>, side: f32 },
    /// Hold the wheel at `steer` (-1..1), ask `speed`, brake by `brake`
    /// (0..1), handbrake on or off.
    Hold {
        speed: f32,
        steer: f32,
        brake: f32,
        handbrake: bool,
    },
    /// Send nothing new: the controls stay as last sent.
    Keep,
}

const STOP: Order = Order::Hold {
    speed: 0.0,
    steer: 0.0,
    brake: 1.0,
    handbrake: false,
};

/// A driver's running reaction (the follower's +0x330) and its count
/// (+0x32C).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ReactState {
    pub reaction: u8,
    pub count: u32,
}

impl ReactState {
    /// One think: `m` the car ahead measured (`None` with none, which
    /// clears it), `roll` a random 0..1 for the choice, `pick` a random
    /// number for the swerve's count. `None`: no reaction, the traffic
    /// driver drives.
    pub fn step(&mut self, m: Option<&Measure>, roll: f32, pick: u32) -> Option<Order> {
        let Some(m) = m else {
            *self = Self::default();
            return None;
        };
        if self.reaction == 0 {
            self.count = 0;
            self.reaction = choose(m, roll)?;
        }
        Some(match self.reaction {
            1 => STOP,
            2 => {
                if m.speed < 5.0 && m.time > 2.0 && m.gap > 7.0 {
                    Order::Drive {
                        speed: Some(CREEP_SPEED),
                        side: 0.0,
                    }
                } else if m.time < 5.0 || m.speed < 2.0 {
                    STOP
                } else {
                    Order::Drive {
                        speed: None,
                        side: 0.0,
                    }
                }
            }
            3 => Order::Hold {
                speed: 0.0,
                steer: -1.0,
                brake: 0.0,
                handbrake: true,
            },
            4 => {
                if self.count == 0 {
                    self.count = pick % 15 + 1;
                }
                if m.square > 0.997 && m.time < 2.0 - 0.1 * self.count as f32 {
                    self.count = 0;
                    self.reaction = if m.side < -0.5 { 3 } else { 5 };
                    // The switch takes this think (nothing new is sent);
                    // the new one runs from the next.
                    return Some(Order::Keep);
                }
                if m.time >= 0.1 {
                    Order::Drive {
                        speed: Some(SWERVE_SPEED),
                        side: if m.side < 0.0 {
                            -SWERVE_SIDE
                        } else {
                            SWERVE_SIDE
                        },
                    }
                } else {
                    Order::Hold {
                        speed: 1.0,
                        steer: 0.0,
                        brake: 0.0,
                        handbrake: false,
                    }
                }
            }
            5 => {
                if m.time >= 1.0 {
                    Order::Drive {
                        speed: Some(SWERVE_SPEED),
                        side: 0.0,
                    }
                } else {
                    if m.side < -1.25 {
                        self.reaction = 6;
                        self.count = 0;
                    }
                    Order::Hold {
                        speed: 0.0,
                        steer: -1.0,
                        brake: 1.0,
                        handbrake: false,
                    }
                }
            }
            6 => Order::Hold {
                speed: 1.0,
                steer: 1.0,
                brake: 0.0,
                handbrake: true,
            },
            _ => {
                // 7: the wheel one way then the other, five times, then 4.
                let steer = if self.count & 1 != 0 { -1.0 } else { 1.0 };
                if self.count > 4 {
                    self.count = 0;
                    self.reaction = 4;
                } else {
                    self.count += 1;
                }
                Order::Hold {
                    speed: 0.0,
                    steer,
                    brake: 0.0,
                    handbrake: false,
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    fn m(time: f32, side: f32) -> Measure {
        Measure {
            gap: 10.0,
            speed: 10.0,
            time,
            square: 0.5,
            side,
            no_class: false,
        }
    }

    // The 1.8 s line is the double at 0x820F9250 (its high word as a float
    // reads 1.975).
    #[test]
    fn reaction_seven_is_picked_over_one_point_eight_seconds() {
        assert_eq!(choose(&m(1.81, 0.0), 0.7), Some(7));
        assert_ne!(choose(&m(1.79, 0.0), 0.7), Some(7));
        assert_ne!(choose(&m(1.9, 0.0), 0.9), None);
    }

    // 0x822AB710's table, in its order, and nothing beyond 2 s.
    #[test]
    fn the_reaction_is_chosen_by_the_360s_table() {
        assert_eq!(choose(&m(2.5, 0.0), 0.0), None);
        let mut no_class = m(1.0, 0.0);
        no_class.no_class = true;
        assert_eq!(choose(&no_class, 0.9), Some(2));
        assert_eq!(choose(&m(1.99, 0.0), 0.7), Some(7));
        assert_eq!(choose(&m(1.5, 0.3), 0.2), Some(3));
        assert_eq!(choose(&m(1.5, 0.8), 0.3), Some(5));
        assert_eq!(choose(&m(1.5, 0.8), 0.5), Some(4));
        assert_eq!(choose(&m(1.5, 2.0), 0.1), Some(4));
    }

    // 0x822AB0B0: reach 50 m, 8 m of height, and closing at all.
    #[test]
    fn only_a_closing_car_near_enough_is_measured() {
        assert!(measure(51.0, 0.0, 10.0, 0.0, 1.0, 0.0, false).is_none());
        assert!(measure(20.0, 9.0, 10.0, 0.0, 1.0, 0.0, false).is_none());
        assert!(measure(20.0, 0.0, 5.0, -5.0, 1.0, 0.0, false).is_none());
        let got = measure(20.0, 1.0, 8.0, 2.0, 1.0, 0.0, false).unwrap();
        assert_eq!(got.time, 2.0);
        assert!(reacts(false) && !reacts(true));
    }

    // 7 jinks five times, then swerves; a swerve gone square on and close
    // turns into the brake, which spins out past -1.25 m.
    #[test]
    fn jink_then_swerve_then_brake_then_spin_out() {
        let mut s = ReactState::default();
        let mut steers = Vec::new();
        for _ in 0..6 {
            match s.step(Some(&m(1.99, 2.0)), 0.5, 0) {
                Some(Order::Hold { steer, .. }) => steers.push(steer),
                o => panic!("{o:?}"),
            }
        }
        assert_eq!(steers, [1.0, -1.0, 1.0, -1.0, 1.0, -1.0]);
        assert_eq!(s.reaction, 4);
        // Swerve: count 1 (pick 0), aims 3 m to its side at 15 m/s.
        assert_eq!(
            s.step(Some(&m(1.5, 0.6)), 0.5, 0),
            Some(Order::Drive {
                speed: Some(15.0),
                side: 3.0
            })
        );
        assert_eq!(s.count, 1);
        let mut close = m(0.5, 0.6);
        close.square = 0.999;
        s.step(Some(&close), 0.5, 0);
        assert_eq!(s.reaction, 5);
        s.step(Some(&m(0.5, -1.5)), 0.5, 0);
        assert_eq!(s.reaction, 6);
        // No car ahead clears it.
        assert_eq!(s.step(None, 0.5, 0), None);
        assert_eq!(s, ReactState::default());
    }

    // 2: creeps when slow and far enough, else stops close or slow.
    #[test]
    fn a_creep_creeps_or_stops() {
        let mut s = ReactState {
            reaction: 2,
            count: 0,
        };
        let mut far = m(3.0, 0.0);
        far.speed = 3.0;
        assert_eq!(
            s.step(Some(&far), 0.0, 0),
            Some(Order::Drive {
                speed: Some(4.0),
                side: 0.0
            })
        );
        assert_eq!(s.step(Some(&m(1.0, 0.0)), 0.0, 0), Some(STOP));
    }
}
