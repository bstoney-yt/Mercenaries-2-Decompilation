//! An overturned tank turned back up ([`Physics::right_vehicle`]): its
//! turret and gun, bodies of their own, come with its hull. The tank is a
//! hand-written stand-in; no game data is read.

use super::*;

const DT: f32 = 1.0 / 60.0;

fn bodies(p: &Physics, id: VehicleId) -> [r::RigidBodyHandle; 3] {
    let v = p.vehicles[id.0].as_ref().unwrap();
    let h = v.hinge.as_ref().unwrap();
    [v.controller.chassis, h.body, h.gun.as_ref().unwrap().body]
}

/// How far up its up points (1: upright).
fn up(p: &Physics, id: VehicleId) -> f32 {
    p.vehicle_transform(id).unwrap().y_axis.y
}

/// Where the turret and the gun are, seen from the hull.
fn on_hull(p: &Physics, id: VehicleId) -> [r::Pose; 2] {
    let [hull, turret, gun] = bodies(p, id).map(|b| *p.world.bodies[b].position());
    [hull.inv_mul(&turret), hull.inv_mul(&gun)]
}

/// The stand-in tank on level ground, made lying over by `roll` degrees and
/// left for 3 s with its turret asked round to 0.5 rad, or until it is about
/// to come up by itself: still overturned (its up under 0.5) either way.
fn laid_over(roll: f32) -> (Physics, VehicleId) {
    let mut p = Physics::new();
    p.world.insert_collider(
        r::ColliderBuilder::cuboid(200.0, 1.0, 200.0).translation(-r::Vector::Y),
        None,
    );
    let hull = (Vec3::new(-1.5, 0.3, -3.3), Vec3::new(1.5, 1.6, 3.3));
    let spec = VehicleSpec {
        bounds: hull,
        hull,
        mass: 32_000.0,
        ..super::tests::gun_tank()
    };
    let over = Quat::from_rotation_z(roll.to_radians());
    let id = p.add_vehicle_turned(&spec, Vec3::Y * 3.0, over);
    for _ in 0..180 {
        if up(&p, id) > 0.3 {
            break;
        }
        p.turn_turret(id, 0.5);
        p.step(DT);
    }
    let lay = up(&p, id);
    assert!(lay < 0.5, "laid over {roll}: up {lay} before it is righted");
    (p, id)
}

const ROLLS: [f32; 6] = [90.0, -90.0, 120.0, -120.0, 150.0, -170.0];

// The 360 moves all of an object's bodies by what its main one was moved
// (0x82181D78); that righting does so too is inferred. Before, the turret and
// gun stayed 1.5 m under the hull.
#[test]
fn a_tank_turned_up_takes_its_turret_and_gun_along() {
    for roll in ROLLS {
        let (mut p, id) = laid_over(roll);
        let was = on_hull(&p, id);
        p.right_vehicle(id);
        let up = up(&p, id);
        assert!(up > 0.999, "laid over {roll}: up {up}");
        for (was, now) in was.iter().zip(on_hull(&p, id)) {
            let off = vec3(was.translation).distance(vec3(now.translation));
            assert!(off < 1e-3, "laid over {roll}: {off} m off its place");
            let turned = was.rotation.inverse() * now.rotation;
            assert!(turned.w.abs() > 0.99999, "laid over {roll}: {turned:?}");
        }
        for b in bodies(&p, id) {
            assert_eq!(vec3(p.world.bodies[b].linvel()), Vec3::ZERO);
        }
    }
}

// Before, the hinges pulled hull and turret together and threw the tank: at
// up to 45 m/s, one 53 m aside and one 15 m up.
#[test]
fn a_tank_turned_up_comes_down_where_it_lay() {
    for roll in ROLLS {
        let (mut p, id) = laid_over(roll);
        p.right_vehicle(id);
        let at = |p: &Physics| p.vehicle_transform(id).unwrap().w_axis.truncate();
        let from = at(&p);
        let (mut aside, mut rise) = (0.0f32, 0.0f32);
        for _ in 0..180 {
            p.step(DT);
            let went = at(&p) - from;
            aside = aside.max(went.with_y(0.0).length());
            rise = rise.max(went.y);
        }
        let up = up(&p, id);
        assert!(
            aside < 0.3 && rise < 0.1 && up > 0.99,
            "laid over {roll}: {aside} m aside, {rise} m up, up {up}"
        );
    }
}
