# 0030: Large tables in pages

| Status | Date | PR | Release |
|---|---|---|---|
| accepted | 2026-12-31 | #155 | |

> Every table renders at most 200 rows at first, with buttons to show more or all of them.
> Filter, sort and export still work on every row, so pages for big clusters
> stay responsive under live updates.

## Problem

`DataTable` renders every row it receives. It has no paging and no
virtualization (`web/src/ui.tsx`, the `rows.map` in the table body). Some
tables grow with the cluster:

- Workloads: every Deployment, StatefulSet and DaemonSet of the cluster,
  and every unhealthy pod (`src/integrations/kubernetes.rs`, `overview`).
- Updates: one row per distinct image or chart.
- Infrastructure: one row per guest.

With live updates (RFC 0009), a refetched envelope always differs from
the last one, because `fetched_at` changes. So the stream sends it again,
for `k8s` at least every 10 s and up to every 2 s while pods churn. Each
push replaces the query data, and the table re-sorts, re-filters and
renders every row again. Typing in the filter does the same on every
keystroke. A cluster with a few thousand workloads means thousands of
rows rendered on each push. No numbers have been measured yet: the first
test case below records them.

## Proposal

- `DataTable` renders the first 200 rows of its sorted and filtered view.
  Below the table: `Showing 200 of N`, a `Show 200 more` button and a
  `Show all` button.
- Filter and sort still run over every row. Changing the filter or the
  sort goes back to the first 200 rows of the new view.
- A live update keeps the number of rows shown and the scroll position:
  a user who clicked `Show all` keeps seeing all rows.
- Export (RFC 0029) is unchanged: it exports every filtered and sorted
  row, not only the rendered ones.
- A table of 200 rows or fewer looks exactly as it does today, with no
  footer.
- The footer uses the existing `Button` and design tokens only
  (`DESIGN.md`).

### Configuration

| Env | Default | |
|---|---|---|
| none | | The page size is a constant (200) in `web/src/ui.tsx`. A key can follow if a lab needs another size |

### Logs and metrics

| | |
|---|---|
| none | The change runs in the browser. The server sends the same data as before |

## Alternatives

| Option | Why not |
|---|---|
| Virtualized rows (`@tanstack/react-virtual`) | A new dependency. Rows have variable heights (badges, links, wrapped cells), and the sticky header and in-page search need extra work. It can follow if pages are not enough |
| Server-side paging of queries | Changes the query API, the live stream and the role filter. Filter and export would need the server |
| Truncating rows in the backend (as the 50 events are) | Hides data: every workload must stay findable through the filter |
| A config key for the page size | A choice nobody has asked for yet. It can be added later without breaking anything |

## Test cases

| # | Case | Expected |
|---|---|---|
| 1 | Workloads table with 5000 synthetic rows, live update pushed | Render time before and after the change recorded in the implementation PR |
| 2 | Table with 200 rows or fewer | Renders as today, no footer |
| 3 | Table with 1000 rows | 200 rows rendered, `Showing 200 of 1000`. `Show 200 more` renders 400. `Show all` renders 1000 |
| 4 | Filter text typed on 1000 rows | Filters all rows, shows the first 200 matches, and the count is the number of matches |
| 5 | Sort clicked while 400 rows are shown | Sorts all rows and shows the first 200 of the new order |
| 6 | Live update while 400 rows are shown | Still 400 rows shown, no jump to the top |
| 7 | CSV and JSON export with 1000 rows and 200 shown | The file holds all 1000 filtered and sorted rows |
| 8 | Footer styles | Tokens and the existing `Button` only, no raw Tailwind shades, no `dark:` variants |

## Testing and rollout

- **Tests:** a component test for the paging state (cases 2 to 7). The web
  build covers the types. A manual check of case 1 on a large synthetic
  table.
- **Rollout:** the next minor version. No upgrade steps, no new config.
- **Off switch:** none: roll back to the earlier image.
