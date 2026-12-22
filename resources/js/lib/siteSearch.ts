/** How well a row fits what was typed; lower is better, and null is no match. */
function rank(name: string, address: string, typed: string, words: string[]): number | null {
    if (name.startsWith(typed)) return 0;
    if (name.includes(typed)) return 1;
    if (words.every((word) => name.includes(word))) return 2;
    return words.every((word) => name.includes(word) || address.includes(word)) ? 3 : null;
}

/** The rows whose name or address has every word: names that start with it first, then names, then addresses. */
export function searchRows<T>(rows: T[], query: string, textOf: (row: T) => [name: string, address: string]): T[] {
    const typed = query.trim().toLowerCase();
    if (!typed) {
        return rows;
    }
    const words = typed.split(/\s+/);
    return rows
        .map((row) => {
            const [name, address] = textOf(row);
            return { row, rank: rank(name.toLowerCase(), address.toLowerCase(), typed, words) };
        })
        .filter((found): found is { row: T; rank: number } => found.rank !== null)
        .sort((a, b) => a.rank - b.rank)
        .map(({ row }) => row);
}

export const searchSites = <T extends { name: string; domain: string }>(sites: T[], query: string): T[] =>
    searchRows(sites, query, (site) => [site.name, site.domain]);
