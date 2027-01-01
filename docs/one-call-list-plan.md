# Plan: one list of calls for Call detection and Call measurements

Status: built, 2027-01-01. What differs from the plan is under "As built".

Call detection (In-built) and Call measurements find calls with different code, so the two
tabs list different calls for the same recording. This plan makes them use one list.

## What was measured

310 recordings with bats and 106 without, from `bat-demo-sounds` and `no-bat-sounds`.

| | Call detection | Call measurements |
|---|---|---|
| Found by | `call_detect` | `pulse_find` |
| Sounds in the bat recordings | 31,479, of which 20,901 bat calls | 25,990, and 5,815 faint |
| Sounds in the recordings without bats | 34,875, of which 12,948 named bat calls | 28,001, and 5,088 faint |
| Time for 1 s of sound | 0.0045 s | 0.088 s, nearly all for the figures |

- 23% of the detector's bat calls (4,818) have no measured sound at the same time. In a sample
  of 20 pictures, about half were echoes just after a call, and the others real calls.
- 345 of them are loud (25 dB or more over the noise) and not just after a measured sound.
  For 259 of these, `pulse_find` had joined overlapping calls or echoes into one sound, and
  only one was measured.
- The detector misses calls in the first 0.1 s of a file, where it learns the noise level, and
  faint calls of feeding buzzes.
- The figures are about as near to the bat book when they are measured from the detector's
  calls: the median length difference is 34 to 38% (now 35%), the peak 9% (now 8%), and the
  right species is in the first 5 for 25 to 26% (now 27%). This test is coarse: compare the
  start, end and peak of matching calls in step 2 too.
- The detector can work in pieces of 4 s. When each piece also reads the sound before it, this
  share of the detections is the same as in one run over the whole file:

| Sound read before each piece | Bat recordings | Without bats |
|---|---|---|
| 2 s | 94.7% | 83.4% |
| 4 s | 98.2% | 91.0% |
| 8 s | 99.7% | 94.8% |

## Proposal

The detector's list is the one list, and Call measurements measures each call in it. The
detector has the user's settings, the kinds (bat call, tone, noise, ...) and the trains, and it
is fast enough to search everything.

`pulse_find` stays for live sound, for a selection that is measured as one sound, and for
sounds under the detector's band (15 kHz).

The other way round, with `pulse_find` as the source, was not chosen: it has no settings, it
joins overlapping calls, and the rules for the kinds would need tuning again.

## Steps

Each step can be merged on its own.

1. **The detector works in pieces.** A `Measure` in `call_detect`, with pieces of about 16 s and
   8 s of sound before each. In a long recording, the calls in view are then found without
   reading everything before them. No visible change.
2. **Call measurements uses the detector's calls.** The figures never add, remove, join or split
   a call. A call that can't be measured stays in the list without figures. Kept sets are
   `call-figures-3`.
3. **Call detection reads the same pieces.** The two lists are then the same. Detections are
   `calls-5`.
4. **Echo gaps are joined in the detector**, not after measuring, so a horseshoe bat's call is
   one call in both tabs.
5. **Calls at the start of a file are found.** The detector reads the first 50 ms twice.
6. **Echoes are marked.** A fainter sound just after a call, at the same frequencies, gets the
   kind Echo. The rule needs more checked examples than the 20 above: `pulse_find`'s rule
   (within 30 ms, 12 dB fainter) also removes real calls.

Steps 4 to 6 each change what the detector finds, so each needs a new detector version and a
new run of the corpus test.

## Tests

- The pieces give what one run over the whole recording gives, within the figures above.
- On the 416 recordings: the counts of each kind before and after, above all bat calls in the
  recordings without bats.
- For the same part, both tabs, the marks, the CSV and the MP4 have the same number of calls.
- Sets kept as `calls-4` and `call-figures-2` still open, and Regenerate works or says why not.

## As built

- The detector's pieces are 8 s, and 99.8% (bat recordings) and 94.9% (others) of the
  detections are those of one run over the whole file.
- Call measurements has pieces of 2 s, so that the first figures come as soon as before. Each
  searches the whole 8 s piece around it. In the 416 recordings both tabs have the same sounds.
- A call is an echo when it starts within 30 ms of the end of a bat call, has no other
  frequencies, and is at least 10 dB quieter (18 dB after the first 8 ms).
- Sounds under 15 kHz that are less than 15 dB over the noise are left out.
- Comparing the lists showed two faults of the detector, which Call detection had too. Both are
  corrected in `calls-5`. Calls at one frequency raised the noise floor until they were under it,
  and a loud call with reverberation of more than 100 ms was dropped as background. Of 2,062 long
  calls, 1,823 are now found whole (1,742 before), and the recordings without bats have 11,870
  false bat calls (12,283 before).
- A set kept as `call-figures-2` stays as it is. Regenerate says that it was made by an earlier
  version.

## Decisions of the owner, 2027-01-01

1. **Echoes:** grey, with the name Echo. They are not counted as bat calls or in the medians.
2. **What Call measurements lists at first:** bat calls and single calls, with their echoes.
   Other sounds are one press away. Without any bat call, the other sounds are listed.
3. **Sounds under 15 kHz:** not asked. Only in Call measurements, as before.
