10WH (10x Win Hunt)

## Description

Every search query read all face clusters of the library, built a result for each one, and then threw away every result whose name did not match (`search_query_service.dart:70`, `getAllFace` in `search_service.dart`). Unnamed clusters have an empty name, so they could never match. This runs for everyone with face recognition on, each time typing pauses, also when the query has nothing to do with people.

`getAllFace` now takes an optional name filter. Search passes its existing rule ("contains the query, ignoring case"). The people that match are picked first, and only their clusters are read. If nobody matches, the face database is not read at all.

**The whole query** (median ms until the last result is in; 40 named people, one face per photo):

| Query | 10k photos | 87k, median (p90) | 200k | 87k, mid-range phone (simulated) | 87k, older phone (simulated) |
|---|---|---|---|---|---|
| nothing matches ("zzqx") | 22 -> 10 | 275 (312) -> 45 (50) | 538 -> 109 | 706 -> 82 | 1,037 -> 126 |
| one person ("alice 1") | 22 -> 12 | 263 (277) -> 47 (52) | 526 -> 100 | 691 -> 103 | |
| four people ("alice") | 19 -> 12 | 261 (280) -> 48 (60) | 520 -> 104 | 669 -> 128 | 1,097 -> 183 |
| a year ("2024") | 22 -> 10 | 252 (289) -> 44 (73) | 510 -> 106 | 761 -> 97 | |
| one letter, no people ("p") | 32 -> 20 | 316 (342) -> 113 (154) | 726 -> 310 | 910 -> 235 | 1,469 -> 457 |
| one letter, 32 of 40 people ("a") | 24 -> 26 | 292 (320) -> 241 (276) | 660 -> 510 | 1,012 -> 549 | 1,744 -> 1,026 |

So a query that matches no or few people gets about 5-6x faster in a large library and about 2x in a small one. A letter that most names contain gains little (1.2x at 87k), because most faces still have to be read.

**What the user waits for:** the app waits 314 ms after the last key, runs the query, and shows results as they come in. On the simulated mid-range phone with 87k photos, "alice" is complete after about 1.0 s before and 0.45 s after. Magic search was replaced by an empty answer in all these runs. It runs next to the other searches and shows its results separately, so with it on, the loading indicator can stay longer than these numbers.

**Longest UI freeze** at 87k: "zzqx" 97 -> 20 ms, "alice" 89 -> 20 ms, "p" 89 -> 56 ms, "a" 113 -> 99 ms. On the simulated mid-range phone "alice" goes from 311 to 63 ms.

**The people step alone** at 87k: 219 -> 0.1 ms when nobody matches, 219 -> 4 ms for one person, 204 -> 14 ms for four, 192 -> 145 ms for 32 of 40. This step is more than 10x faster unless many people match. The whole query is not.

**Other cases** (87k, whole query):

| Case | Before -> after |
|---|---|
| Typing on while the previous query still runs, second query 100 ms later | 242 -> 50 ms (200k: 827 -> 113) |
| Same, 314 ms later, simulated mid-range / older phone | 733 -> 114 ms / 1,611 -> 237 ms |
| Half as many faces: no match / one person / "a" | 116 -> 53 / 113 -> 48 / 232 -> 209 ms |
| 5 named people: no match / one person | 220 -> 39 / 206 -> 52 ms |
| 400 named people: no match / 40 people / 320 people | 206 -> 40 / 231 -> 47 / 315 -> 217 ms |
| 900 photos, all six queries | 8-13 ms before, about 1 ms less after |

**Where it is slower:** if every face in the library belongs to a named person and the query matches nearly all of them, looking up clusters one by one costs more than reading everything. The people step then goes from 208 to 250 ms at 87k (whole query 306 -> 316 ms) and from 476 to 625 ms at 200k.

**Behaviour**

- I compared old and new for 42 queries in 5 sort orders at 10k, 87k and 200k: upper and lower case, accents, spaces, symbols, ignored, hidden and pinned people, people with several clusters, a cluster linked to two people, manually added photos, people without photos and people below the minimum cluster size. The people, names, counts and photos are the same in all 630 comparisons.
- The order is the same too, except between people with exactly the same name when sorting by name. Today their order can already change from one search to the next. The photos inside a result come in random order from the database, before and after, so the preview photo can still differ between two searches.
- Overlapping searches return the same results as single ones.
- **Links to deleted people:** `getAllFace` also deletes the link between a cluster and a person that no longer exists. Typing a query no longer does that; a search now only reads. The cleanup still happens when the People section on the search tab loads, on the people pages, and in the person sync. Deleting a person already removes the links on that device. One small difference: if a cluster is linked to both a deleted and an existing person, its photos can stay missing from that person's search result until one of these runs. Today the first search cleans it up and the next one shows them.
- Above 10,000 matching clusters it reads all clusters as before, because SQLite refuses more than 32,766 values in one query. No search result depends on which way is used.
- In local gallery mode nobody has a name, so the people step returns nothing right away.

**Risk:** low. The other callers of `getAllFace` do not pass a filter and run the same code as before. No stored data changes.

**Not tested:** no phone, no iOS or Android run. Numbers are from optimised (AOT) builds on the Linux test machine (x86), 5 to 15 runs each, old and new alternating, with the real Rust and SQLite code and made-up libraries. The city and country data is made up as well, with realistic sizes. The phone columns slow down one CPU core. Drawing the results is not included. Slow networks and dropped connections do not apply: this only reads local data. A process killed halfway leaves nothing behind, because a search no longer writes.

What is left of a query is mostly the city and country lookup, which this PR does not touch.

## Tests

- New `test/services/search_service_people_test.dart` runs the real `SearchService` on a small library: a filtered call returns the same people in the same order as filtering the full list (all sort orders, accents, ignored people, shared and orphaned clusters, manual photos); no link is deleted; only matching clusters are read; a person with 40,000 clusters works; local gallery returns nothing.
- `test/services/search_query_service_test.dart`: one existing test changed. It applies the rule the query service now passes in and still checks that "aLeX" keeps Alex and Alexander and drops Sam. A new test covers case, accents, spaces and empty names.
- I broke the change in nine ways (for example no deletion guard, no cluster limit, case-sensitive matching). Each time at least one test failed.
- `flutter test test/services` plus every other test file that mentions search, people or faces: all 214 pass.
- `flutter analyze` on the touched files: no issues. `dart format`: clean.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_01KzXQpdrhRFcsdJNv7uPmat
