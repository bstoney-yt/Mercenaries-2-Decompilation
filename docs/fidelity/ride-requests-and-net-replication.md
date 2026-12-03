# Ride requests, ride aim and the network replicator

This page covers the uncited functions of 0x8246A000-0x82473FFF of the
Xbox 360 program. About half are the co-op network layer (sessions,
bit packing, the replicator and its message channels); the rest are
the packed ride requests and the riding aim that single player uses
too. The network half is named so it can be found later; co-op is
parked.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-03, tag `ridenet-2026-12-03`). Riding and hijacking are
described in [riders.md](riders.md) where present.

## Summary

- Traced: **packed ride requests.** `Player_UseKeyRide` hands a packed
  request to `Hijack_Start` 0x82470730 (named for its main case). The
  request word holds the seat index in its top 4 bits and the request
  kind in bits 15-19; an optional 15-bit value (0-0x7FFF, read as 0-1)
  scales a segment length. For a takeover the code:
  1. checks the seat can be entered (`Seat_CanEnter`);
  2. if someone holds the seat, cancels their hijack script action
     (`MrxActionHijack.ActionHijackCancel`);
  3. when `Hijack_IsAllowed` 0x8246F200 agrees, calls the Lua function
     `EnterBestAvailableSeat(rider, vehicle, seat, true)`
     (`Seat_EnterBestAvailable` 0x82470AE8);
  4. for request kinds 1 and 6 (or a takeover) posts a kind-4 event to
     the rider queue 0x831C2498 instead.
- Traced: `Hijack_NotifyRider` 0x82470B90 posts the same rider event
  when either side's state is 2, 9, 10 or 15.
- Traced: **ride aim.** `RideAim_Update` 0x8246BF88 and
  `RideAim_Apply` 0x8246B900 (from `Player_RideAim`/`Player_RideAimUpdate`)
  turn the aim direction into yaw and pitch, clamp them to the seat's
  limits (`RideAim_ClampAngles` 0x8246E960) and pick the seat's weapon;
  `RideAim_SeatAllowsWeapon` 0x8246C710 rejects one weapon hash per
  seat slot. Open: the weapon names behind those hashes.
- Traced: **bit packing** (`NetPack_*`): values in 0-1 travel as a byte
  (0 and 255 exact) or a 15-bit word with a sign bit; ranges are mapped
  onto 0-1 first (`NetPack_EncodeRange` 0x8246F118).
- Traced: **the replicator** (`NetReplicator_Ctor` 0x824729C8) sizes its
  channel id for 17 channels and names 16 of them: briefing, scripted,
  hudmsg, layer, buffered, marker, dynamic obj, gameplay, dynamic tree,
  initialize, melee, inventory, objective, reporting, dangerous bld,
  support.

## The port today

| What | 360 | Rust |
|---|---|---|
| Takeover of an occupied seat | cancels the occupant's hijack action, then Lua `EnterBestAvailableSeat` | not checked against this path |
| Network layer | present | none (single player) |

## Port checklist

1. When a seat is taken from an AI that is itself mid-hijack, cancel
   that hijack first (`ActionHijackCancel`), as the 360 does.

## Measurement

Coverage: 85 functions newly cited (all named, tag
`ridenet-2026-12-03`): 9,995 to 10,080 of 38,832 functions (25.74% to
25.96%). Every function of 0x8246A000-0x82473FFF is now cited.

## Still open

- The weapon hashes in `RideAim_IsAimWeaponHash` and
  `RideAim_SeatAllowsWeapon`.
- The seventeenth channel, if it exists.

## Every function (address and name)

0x8246A0A8 `NetSession_UpdateLocal`, 0x8246A1F0 `NetSession_UpdateSlots`, 0x8246A420 `NetSession_FrameUpdate`, 0x8246A848 `NetSession_Step`, 0x8246AA18 `NetSlotRec_Copy`, 0x8246AB10 `NetSession_HostSlot`, 0x8246AB88 `NetSession_Pump`, 0x8246B178 `NetSession_FindPeer`, 0x8246B330 `NetSession_IsConnected`, 0x8246B3E8 `NetSession_Transport`, 0x8246B408 `NetSession_PeerReady`, 0x8246B4C0 `SortByFloat8`, 0x8246B638 `RideAim_DirToAngles`, 0x8246B6F8 `RideAim_ClampDir`, 0x8246B788 `NetPack_UnpackDir`, 0x8246B850 `RideAim_Clear`, 0x8246B900 `RideAim_Apply`, 0x8246BF88 `RideAim_Update`, 0x8246C418 `NetRideAim_Serialize`, 0x8246C690 `RideAim_IsAimWeaponHash`, 0x8246C710 `RideAim_SeatAllowsWeapon`, 0x8246C848 `RideAim_Reset`, 0x8246D590 `NetRideAim_Receive`, 0x8246DA38 `RideAim_FromVehicle`, 0x8246DE18 `RideAim_ToVehicle`, 0x8246E238 `NetRideAim_SerializeFlags`, 0x8246E530 `RideAim_FindWeapon`, 0x8246E680 `RideAim_CollectWeapons`, 0x8246E7E8 `RideAim_AngleRange`, 0x8246E8D8 `NetPack_Word64`, 0x8246E960 `RideAim_ClampAngles`, 0x8246EA80 `RideAim_AngleLimits`, 0x8246EB78 `NetPack_Word32`, 0x8246EBF0 `NetPack_EncodeUnitByte`, 0x8246ECD0 `NetPack_ByteWithSign`, 0x8246EDC8 `NetPack_DecodeUnitByte`, 0x8246EE60 `NetPack_EncodeClamp01`, 0x8246EEF0 `NetPack_ByteFlags`, 0x8246F058 `NetPack_Byte01`, 0x8246F118 `NetPack_EncodeRange`, 0x8246F188 `NetPack_Byte`, 0x8246F200 `Hijack_IsAllowed`, 0x8246F388 `NetId_Pack`, 0x8246F460 `NetId_Serialize`, 0x8246F660 `SortPairsByKey`, 0x8246FA38 `NetRide_BuildState`, 0x8246FC98 `NetRide_SerializeState`, 0x824703A0 `Seat_FindRider`, 0x824704B8 `Seat_CountRiders`, 0x82470730 `Hijack_Start`, 0x82470AE8 `Seat_EnterBestAvailable`, 0x82470B90 `Hijack_NotifyRider`, 0x82470DF0 `Hijack_PushAction`, 0x82470F00 `NetPack_EncodeUnitWord`, 0x82470FD8 `NetPack_WordWithSign`, 0x824710D0 `Xform4_Default`, 0x82471100 `NetMsgA_DeletingDtor`, 0x82471148 `NetPack_String`, 0x82471250 `NetStream_HasSpace`, 0x824712C8 `Int_BitsFor`, 0x82471300 `NetMsgB_DeletingDtor`, 0x82471348 `NetMsgC_DeletingDtor`, 0x82471390 `NetMsgD_DeletingDtor`, 0x824713D8 `NetMsgE_DeletingDtor`, 0x82471420 `NetMsgF_DeletingDtor`, 0x82471478 `NetMsgG_DeletingDtor`, 0x824714D0 `NetChannel_Write`, 0x82471530 `NetChannel_Read`, 0x82471648 `NetMsgH_DeletingDtor`, 0x82471690 `NetChannelSet_Clear`, 0x824716F8 `NetChannelSet_Flush`, 0x82471760 `NetMsgI_DeletingDtor`, 0x824717A8 `NetPlayerInfo_SetName`, 0x82471930 `NetPlayerInfo_Pack`, 0x82471BA0 `NetPlayerInfo_Unpack`, 0x824723D8 `NetPlayerInfo_SerializeName`, 0x82472500 `NetPlayerInfo_Serialize`, 0x824728C0 `NetPlayerInfo_SerializeSlots`, 0x824729C8 `NetReplicator_Ctor`, 0x82473678 `NetReplicator_Dtor`, 0x82473A08 `NetReplicator_DeletingDtor`, 0x82473A60 `NetReplicator_LocalNames`, 0x82473AC0 `NetReplicator_SendInfo`, 0x82473E20 `NetReplicator_ReadInfo`, 0x82473F30 `NetReplicator_BothPlayersIn`.
