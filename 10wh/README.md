# 10x Win Hunt: PRs ready to open

This folder is only for opening the PRs. It is not meant to be merged.

Each fix is on its own branch, `laurens/10wh-<name>`. Its PR text is in `<name>.md` and its title in `prs.tsv`.

- `./open_prs.sh` checks everything and opens nothing.
- `./open_prs.sh --open` opens the PRs in the order below. It skips a branch that already has a PR, so it can be run again.

It needs a GitHub login with write access to pull requests on `laurens-pilot/ente`.

## Ranking

| Rank | Branch name | Win | Risk |
|---|---|---|---|
| 1 | backup-queue-freeze | High | Low to medium |
| 2 | uploaded-file-id-index | High | Medium |
| 3 | unselect-freeze | High, how often it happens is unknown | Low |
| 4 | image-dimensions-header | Medium | Low |
| 5 | selection-lookup | Medium | Low |
| 6 | album-filter-chips | Medium | Low |
| 7 | search-people-lookup | Medium | Low |
| 8 | similar-images-search | Medium | Medium |
| 9 | memory-lane-recompute | Medium, background work only | Medium |
| 10 | local-sync-id-lookup | Low to medium | Low |
| 11 | backup-status-order | Low to medium | Low |
| 12 | similar-images-quadratic | Low to medium | Low to medium |
| 13 | first-sync-fetch-ahead | Low to medium, high with hundreds of albums | Medium |
| 14 | live-photo-zip | Low to medium | Medium |

All numbers come from a Linux test machine and simulated phones, not from real phones.

## On hold

`held/sync-response-window.md` (HTTP/2). The branch is pushed, but the script does not open a PR for it.
