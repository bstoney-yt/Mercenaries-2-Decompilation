//! `--knockdown-check`: people knocked down out of the game's own clips,
//! offscreen, and how they come to lie against their ragdoll's limits.

use m2_assets::ragdoll::{CHEST, HIPS, HumanRagdoll, JointLimits};
use m2_engine::anim::{Skeleton, load_clips_where};
use m2_engine::{CollisionShape, Install, Physics, StaticKey};
use m2_math::glam::{Mat4, Quat, Vec2, Vec3};

/// Jennifer's model: the people's rig.
const PEOPLE_MODEL: u32 = 0x15d8_9832;
/// How many people are knocked down, each out of another clip.
const PEOPLE: usize = 60;
/// How long each falls and lies, steps of a sixtieth of a second.
const STEPS: usize = 300;
/// What the solver may give past a joint's limit, degrees (the check's
/// own).
const GIVE: f32 = 10.0;

/// How far past its cone and plane limits each ragdoll joint is, degrees,
/// on a person whose nodes stand at `nodes`
/// ([`JointLimits::Ragdoll`] says which way each bends).
fn past_limits(doll: &HumanRagdoll, sk: &Skeleton, nodes: &[Mat4]) -> Option<Vec<(u32, f32)>> {
    let body = |b: usize| {
        let bone = &doll.bones[b];
        let n = sk.name_hashes.iter().position(|&h| h == bone.node_hash)?;
        let bind = Mat4::from_cols_array(&bone.bind);
        Some((nodes[n] * sk.inverse_bind[n] * bind, bind))
    };
    let mut out = Vec::new();
    for j in &doll.joints {
        let JointLimits::Ragdoll {
            axes, cone, plane, ..
        } = j.limits
        else {
            continue;
        };
        let ((limb, bind), (other, other_bind)) = (body(j.bone)?, body(j.other)?);
        // Where the limb points, and the joint's axes as the other bone
        // holds them.
        let held = other * other_bind.inverse() * bind;
        let way = limb.transform_vector3(Vec3::from(axes[0])).normalize();
        let along = held.transform_vector3(Vec3::from(axes[0])).normalize();
        let side = held.transform_vector3(Vec3::from(axes[1])).normalize();
        let tilt = way.dot(side).clamp(-1.0, 1.0).asin().to_degrees();
        let swing = (-way.dot(along.cross(side)))
            .atan2(way.dot(along))
            .to_degrees();
        let past = |x: f32, (min, max): (f32, f32)| (min - x).max(x - max).max(0.0);
        let hash = doll.bones[j.bone].node_hash;
        out.push((hash, past(tilt, plane).max(past(swing, cone))));
    }
    Some(out)
}

/// Knocks [`PEOPLE`] people down, each from the middle of another of the
/// game's clips, shoved at 2 m/s, as [`crate::npc`] does the living (their
/// joint motors on), and looks at how they lie 5 s later: every joint
/// within [`GIVE`] degrees of its limits, and nobody folded in two at the
/// waist, hips to chest under two thirds of their distance as bound.
pub fn run(install: &Install) -> anyhow::Result<bool> {
    use anyhow::Context;
    let mut source = install.open_world()?;
    let doll = m2_engine::stream::human_ragdoll(&mut source).context("the human ragdoll")?;
    let sk = Skeleton::from_nodes(&source.model(PEOPLE_MODEL)?.parse()?.nodes);
    let clips = load_clips_where(&mut source, &sk, |_| true)?;
    let node = |h: u32| sk.name_hashes.iter().position(|&n| n == h);
    let (hips, chest) = node(HIPS).zip(node(CHEST)).context("hips and chest")?;
    let apart = |nodes: &[Mat4]| nodes[hips].w_axis.distance(nodes[chest].w_axis);
    let bound = sk.inverse_bind[hips]
        .inverse()
        .w_axis
        .distance(sk.inverse_bind[chest].inverse().w_axis);
    let half = 200.0;
    let ground = CollisionShape::mesh(
        &[
            Vec3::new(-half, 0.0, -half),
            Vec3::new(half, 0.0, -half),
            Vec3::new(half, 0.0, half),
            Vec3::new(-half, 0.0, half),
        ],
        &[[0, 1, 2], [0, 2, 3]],
    )
    .context("the ground")?;
    let shared = std::sync::Arc::new(doll.clone());
    let (mut people, mut joints, mut bent, mut folded, mut worst) = (0, 0, 0, 0, 0.0f32);
    for (k, clip) in clips
        .iter()
        .enumerate()
        .step_by((clips.len() / PEOPLE).max(1))
    {
        let mut p = Physics::new();
        p.add_static(StaticKey::Cell(1), &ground, Vec3::ZERO, Quat::IDENTITY);
        p.set_human_ragdoll(shared.clone());
        let mut pose = clip.sample(&sk, clip.info.duration * 0.5);
        pose.strip_root_motion(sk.root(), Vec2::ZERO);
        let nodes = sk.model_matrices(&pose);
        // Their lowest node just off the ground.
        let low = nodes.iter().map(|m| m.w_axis.y).fold(f32::MAX, f32::min);
        let up = Mat4::from_translation(Vec3::Y * (0.05 - low));
        let nodes: Vec<Mat4> = nodes.iter().map(|m| up * *m).collect();
        let (z, x) = (k as f32).sin_cos();
        let id = p.add_ragdoll_named(
            &sk.name_hashes,
            &sk.parents,
            &nodes,
            Some(&sk.inverse_bind),
            Vec3::new(x, 0.0, z) * 2.0,
        );
        p.power_ragdoll(id, true);
        for _ in 0..STEPS {
            p.step(1.0 / 60.0);
        }
        let lie = p.ragdoll_nodes(id).context("the ragdoll")?;
        let past = past_limits(&doll, &sk, &lie).context("the ragdoll's bones")?;
        people += 1;
        joints += past.len();
        bent += past.iter().filter(|j| j.1 > GIVE).count();
        worst = past.iter().map(|j| j.1).fold(worst, f32::max);
        folded += usize::from(apart(&lie) < bound * 2.0 / 3.0);
    }
    let ok = people > 0 && bent == 0 && folded == 0;
    let verdict = if ok { "PASS" } else { "FAIL" };
    eprintln!(
        "knockdown-check: {verdict} {people} people lying: {bent} of {joints} joints over {GIVE} degrees past their limits (worst {worst:.0}), {folded} folded in two at the waist"
    );
    eprintln!("knockdown-check: RESULT {verdict}");
    Ok(ok)
}
