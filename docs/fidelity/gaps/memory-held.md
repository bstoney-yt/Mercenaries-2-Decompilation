# Memory held by the clips and the archive readers (2026-12-28)

Functional problem, P2. **Both reduced. Measured on the 360's files in a
tool outside the repository; the game's own `memory:` lines on a contract
are still to confirm it.** The log and the other owners are in
[memory-growth.md](memory-growth.md).

## Animation clips

1. **Original** (recovered code):
   - `ResRegAnimation_Load` (0x8240E730) copies a clip's object and buffer
     out of its packfile as they are stored, for all three encodings, and
     keeps that copy until `ResRegAnimation_Unload` (0x8240EDE0) frees it.
     Nothing in it unpacks the keys to keep them. (It asks the clip for two
     poses, to measure how the root moves.)
   - Each evaluation of a clip player (`AnimPose_RemapTracks` 0x8280EDA8)
     asks the clip for its pose at the player's time.
   - The wavelet clips' sampler (0x828B02F8) finds the block of frames that
     time is in, in a cache of unpacked blocks (0x828B0098), or unpacks it
     (0x828AFF98).
   - `AnimSys_Init` (0x82429BF0) makes that cache: 15 blocks of 1,024
     bytes, 30 of 2,048 and 30 of 6,608, 269 KB in all (inferred: the counts
     are given as 3 by 5, 3 by 10 and 3 by 10). A delta or wavelet
     clip that is unloaded has its blocks taken out
     (`ResRegAnimation_ReleaseStreams` 0x8240EFD0).
   - A resource has one count of its users and is unloaded with the last
     (`ResMgr_Release` 0x82846D48), so a clip is there once whoever plays
     it (inferred: not traced for clips).
   - Unknown: which block goes when the cache is full.
2. **Ours, before**: every clip unpacked whole as it was read, 40 bytes a
   track and frame, and again whole for each skeleton it was bound to.
   A hero other than Jennifer, or in another outfit, and a co-op partner
   each read all the clips that fit them again, beside the people's.
3. **Ours, now** (`m2-assets` `animation.rs`): a wavelet or delta clip's
   stored buffer is kept. The 73 interleaved clips have nothing to unpack:
   they are kept as transforms, 40 bytes where the asset has 48. A clip read
   again shares the keys of the one in use, found by all they hold
   (`Keys::shared`), so they are there once for all rigs.
   Unpacked blocks are kept as the 360 does, but up to 16 MB (invented): a
   crowd's would not fit 269 KB, and ours hold whole transforms, not the
   moving values alone.
4. **Measured**, on all 4,232 skeletal clips of the 360's `vz.wad`, their
   words turned round to the PC's order (as many clips, and as many of each
   encoding, as `animation.rs` gives for the PC's archives):

   | | before | now |
   |---|---|---|
   | held | 1,078.8 MB | 89.3 MB, and at most 16 MB of blocks |
   | reading them all in | 4.6 to 5.3 s | 0.3 s |
   | posing 100 clips playing at once, a frame | 0.55 ms | 0.66 ms |
   | 300 clips | 1.95 ms | 2.79 ms |
   | 600 clips | 3.9 ms | 5.9 ms |

   997,504 poses, on frames, between them and outside the clip: none
   differs by a bit. A pose in a block that is not kept takes 0.03 ms at the
   median and 0.16 ms at the most (77,000 poses, each the best of three
   tries). The times are of one thread of the development machine, with
   other work running on it. How many clips a frame of play samples was
   not counted.

   The same clips read again, as another hero's rig does:

   | rigs' sets in use | keys held | held if each had its own | reading the last set |
   |---|---|---|---|
   | 1 | 87.3 MB | 87.5 MB | 0.32 s |
   | 2 | 87.3 MB | 175.0 MB | 0.08 s |
   | 3 | 87.3 MB | 262.5 MB | 0.09 s |

   Beside its keys a set takes 1.8 MB, and some 10 MB at most for what
   binds it to a skeleton (estimated: 32 bytes a clip and bone).

## Archive readers

1. **Original** (recovered code): a read's buffer, the size of the block,
   is taken as the read starts (`ReadReq_Open` 0x82849998) and freed once
   what is in it has been taken in (`ReadReq_FreeBuffers` 0x82849620, called
   by `ResMgr_CommitReady` 0x828473E0). So it keeps no blocks for later. The
   disc cache under it holds files (`DvdCache`,
   [engine-memory-shaders-and-file-cache.md](../engine-memory-shaders-and-file-cache.md));
   its memory was not traced.
2. **Ours, before**: the island's loader and the three prop loaders each
   kept up to 256 MB of blocks, often the same ones.
3. **Ours, now** (`Install::open_loader`): the four share one cache of 192 MB
   (invented, as any cache of ours is). The main thread's reader keeps its
   own, up to 256 MB: what it finds missing would stall a frame. So does
   the texture reader, up to 64 MB, and each short-lived one.
4. **Measured**, the same way: 6,000 requests made up from the archive's
   3,007 models and the textures they name, each asking for all their
   blocks. "Near" drifts through the archive, "anywhere" is at random.

   | caches | holds | near: time a request | anywhere |
   |---|---|---|---|
   | four of 256 MB | 1,020 MB | 6.6 ms | 9.2 ms |
   | one of 256 MB | 255 MB | 5.0 ms | 9.0 ms |
   | **one of 192 MB** | 192 MB | 6.4 ms | 9.8 ms |
   | one of 128 MB | 128 MB | 8.7 ms | 11.0 ms |
   | one of 64 MB | 63 MB | 18.6 ms | 20.8 ms |

   So 192 MB costs the loaders nothing near one another and 0.6 ms a
   request at random.

   The time is that of reading and inflating what was not kept, on the
   loading threads. It is a simulation of what play asks for, not a
   recording of it. Reading a block took 0.5 ms at the median, 15 ms at the
   99th percentile.

## Open

- `memory of animation clips` and `memory of archive readers` of a contract
  on this version, against the 1,021 to 1,068 MB and 954 to 975 MB of the
  same contracts before. The second is to show `island and prop loaders` at
  192 MB or less.
  The first is to come to some 100 MB, and some 10 MB more for each further
  set (another hero than Jennifer, a partner).
- The main thread's reader, the HUD's, and the sounds' short-lived ones
  still keep up to 256 MB each. How full they get was not measured here.
- Textures (1.3 to 1.4 GB in the same logs) are not touched.
