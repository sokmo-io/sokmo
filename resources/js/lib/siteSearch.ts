interface Named {
    name: string;
    domain: string;
}

/** How well a site fits what was typed; lower is better, and null is no match. */
function rank({ name, domain }: Named, typed: string, words: string[]): number | null {
    const [title, address] = [name.toLowerCase(), domain.toLowerCase()];
    if (title.startsWith(typed)) return 0;
    if (title.includes(typed)) return 1;
    if (words.every((word) => title.includes(word))) return 2;
    return words.every((word) => title.includes(word) || address.includes(word)) ? 3 : null;
}

/** The sites whose name or domain has every word: names that start with it first, then names, then domains. */
export function searchSites<T extends Named>(sites: T[], query: string): T[] {
    const typed = query.trim().toLowerCase();
    if (!typed) {
        return sites;
    }
    const words = typed.split(/\s+/);
    return sites
        .map((site) => ({ site, rank: rank(site, typed, words) }))
        .filter((found): found is { site: T; rank: number } => found.rank !== null)
        .sort((a, b) => a.rank - b.rank)
        .map(({ site }) => site);
}
