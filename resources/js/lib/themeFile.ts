import { isThemeName, parseTheme, printTheme, type Problem, type Theme } from './theme';

/*
 * A theme as a file that people send each other. It is the text of lib/theme.ts with one line on top. What comes from
 * somebody else is only read as text: known names and plain colours, and nothing of it is used as anything else.
 */

/** The number goes up when an older Sokmo could read a file wrongly. A new name alone does not need that. */
const FORMAT = 1;

/** So many themes of one's own (MOST_THEMES in src/support/look.rs). */
export const MOST_THEMES = 20;
const TOP = /^#\s*Sokmo theme, format (\d{1,4})\b/m;

/** A theme has about 200 characters, and a careful one with remarks a few thousand. */
const MOST_BYTES = 16 * 1024;

export const themeText = (theme: Theme) => `# Sokmo theme, format ${FORMAT}\n${printTheme(theme)}`;

/** Names that Windows keeps for itself. */
const TAKEN = /^(con|prn|aux|nul|com\d|lpt\d)$/;

/** `Zoë's plum` becomes `zoes-plum.toml`: letters, numbers and lines, on every system. */
export function themeFileName(name: string): string {
    const safe = name
        .normalize('NFKD')
        .replace(/[\p{M}'’]/gu, '')
        .toLowerCase()
        .replace(/[^a-z0-9]+/g, '-')
        .replace(/^-+|-+$/g, '');
    return `${safe === '' ? 'theme' : TAKEN.test(safe) ? `${safe}-theme` : safe}.toml`;
}

/** "Harbour" is there: "Harbour 2". A long name gives way to its number. */
export function freeName(name: string, taken: string[]): string {
    const used = new Set(taken.map((one) => one.toLowerCase()));
    if (!used.has(name.toLowerCase())) return name;
    // Whole letters: some are two units long, and half of one is no name.
    const start = Array.from(name.replace(/ \d{1,3}$/, ''));
    for (let number = 2; ; number++) {
        const next = `${start
            .slice(0, 39 - String(number).length)
            .join('')
            .trimEnd()} ${number}`;
        if (!isThemeName(next)) return freeName('My theme', taken);
        if (!used.has(next.toLowerCase())) return next;
    }
}

export function nameProblem(name: string, others: string[]): string | undefined {
    if (!isThemeName(name)) return 'Use 1 to 40 letters, numbers and spaces.';
    return freeName(name, others) === name ? undefined : 'You have another theme with this name.';
}

export type Read =
    /** `left`: what this Sokmo does not know. `newer`: the file says that it is from a later one. */
    | { theme: Theme; left: Problem[]; newer: boolean }
    /** Why it is no theme, as the end of one sentence, and the lines that are wrong when it nearly is one. */
    | { theme: null; why: string; lines: Problem[] };

const no = (why: string, lines: Problem[] = []): Read => ({ theme: null, why, lines });

export function readTheme(text: string): Read {
    if (text.trim() === '') return no('there is nothing in it');
    // eslint-disable-next-line no-control-regex
    if (/[\0-\x08\x0b\x0c\x0e-\x1f\x7f]/.test(text)) return no('it is not a text file');
    const { theme, problems, skipped } = parseTheme(text);
    const newer = Number(TOP.exec(text)?.[1] ?? FORMAT) > FORMAT;
    if (theme) return { theme, left: skipped, newer };
    // Another kind of text would name a problem in each of its lines.
    const known = /^\s*(background|card|accent)\s*=/m.test(text);
    if (!known) return no('it has no colours of a theme');
    return no(
        problems.length === 1 ? 'one thing in it is wrong' : `${problems.length} things in it are wrong`,
        problems,
    );
}

/** Looks at the size first, then at the bytes, and never trusts the ending: phones do not know .toml. */
export async function readThemeFile(file: File): Promise<Read> {
    if (file.size > MOST_BYTES) return no('it is larger than 16 KB');
    let text: string;
    try {
        text = new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer());
    } catch {
        return no('it is not a text file');
    }
    return readTheme(text);
}

export function saveTheme(theme: Theme): void {
    const url = URL.createObjectURL(new Blob([themeText(theme)], { type: 'application/toml' }));
    const link = document.createElement('a');
    link.href = url;
    link.download = themeFileName(theme.name);
    link.click();
    // Some browsers read it only after the click is over.
    window.setTimeout(() => URL.revokeObjectURL(url), 60_000);
}

/** What the share sheet of this phone takes: the file, else the text, else nothing. */
export function shareable(theme: Theme): ShareData | null {
    if (!window.matchMedia('(pointer: coarse)').matches || !navigator.canShare) return null;
    const file = new File([themeText(theme)], themeFileName(theme.name), { type: 'text/plain' });
    const ways: ShareData[] = [{ files: [file] }, { title: theme.name, text: themeText(theme) }];
    return ways.find((way) => navigator.canShare(way)) ?? null;
}
