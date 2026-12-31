// Paging state of DataTable (RFC 0030): pure, so scripts/paging.test.ts runs
// it without a browser.

export const PAGE = 200;

/** `view` identifies the filter and sort of the rows; a new view starts over. */
export type Paging = { limit: number; view: string };

/** Rows to render: the paging limit while the view is unchanged, else the first page. */
export const limitFor = (p: Paging, view: string): number => (p.view === view ? p.limit : PAGE);

/** Footer of a table with more than one page, else null. */
export function footer(shown: number, total: number): { text: string; more: boolean } | null {
  if (total <= PAGE) return null;
  return { text: `Showing ${Math.min(shown, total)} of ${total}`, more: shown < total };
}
