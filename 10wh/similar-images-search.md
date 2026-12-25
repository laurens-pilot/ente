10WH (10x Win Hunt)

## Description

Opening Similar Images searches the 100 nearest photos for every photo in the library, and only then drops everything past the similarity limit. Most photos have no lookalike, so nearly all of that work is thrown away. In an 87,000-photo library it was almost the whole wait. This only helps people who have machine learning turned on, because the page needs it.

**Cause:** `stored_search_in` (`rust/crates/vecdb/src/store.rs:1104`) had the limit but did not pass it to the search.

**Fix**
- The search now gets the limit and stops early. It stops only once it has its 100 candidates, has then looked at 8 more photos past the limit, the next one is over twice the limit away, and it has met fewer than 16 near photos. The last rule keeps it going inside large groups of near-duplicates.
- If the search finds photo B from A but not A from B, the match now counts for both (`similar_images.rs`). Without this, the early stop would miss slightly more than today.

**Search time in Rust** (`library_groups`, 1 thread, limit 0.04, x86 Linux, synthetic libraries, shipped and fixed version run alternately, median)

| Library | Before | After | Runs each |
|---|---|---|---|
| 10,000, few bursts | 1,191 ms | 197 ms (6.1x) | 10 |
| 10,000, many bursts | 964 ms | 176 ms (5.5x) | 10 |
| 87,000, few bursts | 7,998 ms | 3,025 ms (2.6x) | 10 |
| 87,000, many bursts | 7,012 ms | 2,719 ms (2.6x) | 10 |
| 200,000, many bursts | 21,501 ms | 8,115 ms (2.6x) | 2 |

Peak memory of the search is unchanged. At 87,000 photos with many bursts, 9,876 groups were found instead of 9,877.

**First search in the app** (compiled app code with the real databases, 87,000 photos, many bursts, before and after run alternately, median)

| | Before | After | Runs each |
|---|---|---|---|
| Linux test machine | 6.4 s (6.1 to 6.5) | 2.9 s (2.8 to 3.0) | 3 |
| Simulated mid-range phone | 18.3 and 18.5 s | 8.9 and 9.0 s | 2 |

Peak memory of the app was 595 to 597 MB before and 609 to 613 MB after on the Linux test machine, and about the same in the phone simulation. The search was about 6.5 of the 6.6 s of a full refresh. Loading the photo list, about 0.6 s, is not made faster.

**Accuracy**, against an exact search, on synthetic libraries that were not used to choose the rule (long bursts, time lapses, exact copies, few duplicates, after deletions, 2 to 8,000 photos, six limits from 0.01 to 0.15; 18.5 million pairs):

| | Before | After |
|---|---|---|
| Similar pairs missed | 360,365 | 301,317 |
| Wrong pairs | 0 | 0 |
| Photos missing from the results | 2,169 | 416 |

- It misses fewer pairs in total and at each of the six limits. Most of the gain is in libraries with many exact copies.
- It is not better everywhere: bursts after a big cleanup missed 2 pairs out of 1.5 million (0 before), and time lapses lost 8 photos from the results (1 before). On the data used to choose the rule, long bursts missed 0.6% more pairs than before (53,471 against 53,135).

**Risk:** medium. The search is approximate, so on some real libraries a few groups can differ from today. The other caller with a limit (suggestions for people) gave identical results on 3,000 clusters. Exact search gave identical results.

## Tests

- New test: with a limit, the stored search returns the same matches as the full search. It fails when the near-duplicate rule or the "twice the limit" rule is removed. No test fails when only the "8 more photos" rule is removed.
- New test: a match found from one side counts for both.
- Full `cargo test` for `ente-vecdb` and `ente-photos` passes (1 test ignored, as marked in the code). Clippy with `-D warnings` on both crates and `cargo fmt --check` pass.

**Not tested**
- The older phone simulation with this change. Before it, the first visit took about 32 s there (87,000 photos).
- The app at other library sizes.
- Real phones, iOS or Android, and real photo libraries.
- 200,000 photos without many bursts; the 200,000 row has only 2 runs each.
- The small libraries were scored with one seed per size and shape. Two 8,000-photo sets are not in the comparison, because the run of the old version hit its time limit.
- `cargo audit` and the other checks in `rust/scripts/lint.sh`.
- Slow or dropped connections do not apply: the search runs on the device.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

https://claude.ai/code/session_01KzXQpdrhRFcsdJNv7uPmat
