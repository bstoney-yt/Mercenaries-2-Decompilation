# The VIP of ChiCon001 walked off his roof

Evidence levels are those of [the README](../README.md).

## What happened

In the bot's night run of 2026-12-28 (bf71552c) the Chinese VIP of ChiCon001
looked about, walked off his roof (58 m up) and died on 3 of 4 starts. Before
each fall China had been provoked by her and was pursuing her (`she provoked
Chi`). On the fourth start China was not, and he stayed at his post.

The chain in the port: a provoked faction fights her as a whole for 120 s
(`PURSUIT_SECONDS`, the port's own stand-in). That made the empty-handed VIP a
fighter, and an alert person who has not seen her goes to investigate where she
is. That walk does not look for ledges. What made him alert is not in the log.
A blast of her own is inferred, from the port's code: a hurt is what sets the
alert without a sighting.

## What the original does

- **Turn or go and look (recovered code, 0x822DAFD0).** Nobody with the
  `Pacifist` behaviour does either. A person who has a percept of the noise's
  source is judged by their attitude to it: above -10 (0x82DE8C30) they only
  turn to face it, at or below they get the `investigate` goal. Trespass
  counts as -38 at most.
- **With no percept of the source, the attitude counts as -20**, so he goes to
  look however friendly the armies are. That happens for object events
  (0x822DF388, kind 0x20), which pass none when there is no source or no
  percept of it. A gunshot (0x822DB428) makes the percept first.
- **A prisoner or VIP is no exception (recovered data).** This VIP's template
  has no `Pacifist`, and nothing found in the contract's script stops him or
  sets a relation for him alone.
- **His attitude to her.** China's relation to the PMC starts as the
  Guerrillas' is, and that starts at the middle of "Friendly", about 66; a
  report costs it 10 per hijack, 3 per person hurt, 50 per person killed
  (recovered data, the faction manager's script). By the log's tallies the
  night's two reports cost about 11 and 53. His own attitude falls further
  for a deed of hers he perceives (0x822DEFC0): 160 for a kill, before
  multipliers, and half as much again for one done to himself.
- **Following her (recovered code, 0x822D12A8).** A person with the `Follow`
  role moves to the leader when beyond the role's distance, and gives the role
  up when the leader is hostile to them by their own feeling, dead or too far.
  In that function nothing else about the leader ends it. Which of two goals
  wins is by priority (0x822CFCB0); that was not worked out for this VIP.
- **Attacking** needs an attitude below -33 (`m2_engine::ai_target::attacks`).
- **Ledges (recovered code).** The investigate walk (0x822B49C8) has no ledge
  check of its own. People's path search has one (set in 0x822BEA78), but when
  no way is found the mover heads straight for the goal (0x822D19C8,
  0x822BF1C0). The steering under it then tests for a ledge itself and stops
  him (0x822C38C8; corrected 2027-01-01, see [roof-edges.md](roof-edges.md)).

So the original can send him to look, but would probably have stopped him at
the edge (inferred).

## What the port does now (inferred)

An alert person does not walk after her as a fighter does if all of these hold:
he is empty-handed, his army is not hostile to her, he is no target of the
scripts', and his attitude to her is above -10. This is asked each tick.

- At a post (or strolling), he turns to her and stands where he is.
- Following her (the VIP once rescued), he goes on following, as when calm:
  to within the role's distance, and not over a drop of more than 3 m a step
  ahead of him (that stop is older than this, and invented).

The rest is as it was. He joins the pursuit, is alert, is told where she is and
calls out. He is alert as long as before: not having seen her, he turns, looks
about and is done when the time of the walk he does not make is over (about
14 s; one who walks and leaves his area is done sooner). Having seen her, he is
done 30 s after he last did. With the "smarter soldiers" option on he still
runs for cover from a hit. The armed are not touched. In all the bot logs of
that night this VIP is the only empty-handed person listed as fighting.

Two small things do change besides the walk: he makes no side-steps, and he
takes no steps toward or away from her at arm's length.

The -10 and the turning are the original's. These are assumed:

- that he has a percept of her;
- that his attitude is his army's relation to the PMC until he has one of his
  own (0x822D5948);
- that he does not go after her once he has seen her either. The original's
  attack band (-33) speaks for it, but there he would not be fighting at all;
- that a follower goes on following through the pursuit. Of how he feels about
  her the role asks only whether she is hostile, but the port has no goal list
  to weigh following against looking for her;
- the limit to the empty-handed. The original asks everyone. The port's pursuit
  stands in for the attitudes its armed people would lose.

## Still different

- The original only turns him; the look about and the alert's length are the
  port's, kept.
- Alert and within arm's length of her he can still strike her, as before,
  follower or not. The original would not attack above -33.
- Running for cover (the option, the alpha's own) has no ledge check.
- With no percept of the source, the original's VIP goes to look. Ours stays.
- Deeds of hers that people perceive are tallied, but do not lower their own
  attitude; only the scripts' infractions do. The original's VIP could turn
  hostile that way, and then go.
- A relation the scripts set between one person and her character is not read
  for this, nor for the rest of an attitude to her.
- Armed people investigate at attitudes above -10 while their faction pursues
  her.
- At -10 or below a VIP still goes to look. Since 2027-01-01 that walk stops
  before a ledge ([roof-edges.md](roof-edges.md)).

## Play check (not done)

ChiCon001: provoke China below the VIP's roof (hurt one of its soldiers), then
fire and throw explosives below for two minutes. He may turn to her but should
stay on his roof, and China's armed soldiers should still come for her. Then
rescue him, with China still in pursuit if possible: he should follow her.
