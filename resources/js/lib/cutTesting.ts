/** The classes that cut the text of an element, on it or around it, such as `truncate`. No browser lays out a test. */
export function cuts(text: string): string[] {
    const holder = Array.from(document.querySelectorAll<HTMLElement>('body *')).findLast((element) =>
        element.textContent?.includes(text),
    );
    if (!holder) throw new Error(`“${text}” is not there.`);
    const found: string[] = [];
    for (let at: HTMLElement | null = holder; at; at = at.parentElement) {
        found.push(...Array.from(at.classList).filter((name) => /(^|:)(truncate|line-clamp-\d+)$/.test(name)));
    }
    return found;
}
