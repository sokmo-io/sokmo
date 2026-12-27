/*
 * What a check does on one page: changes the width, opens what can be opened, and reads how it looks.
 * `tab` is the browser of check.mjs. The tests give one of their own.
 */
import { readLook } from './look.mjs';

/** Runs in the page: marks the buttons that open something, one for each kind of thing. */
export function markOpeners(named) {
    const seen = new Set();
    const rows = {};
    // At another width other buttons are there, so nothing stays of the last time.
    for (const old of document.querySelectorAll('[data-opener]')) delete old.dataset.opener;
    return [...document.querySelectorAll('button')]
        .filter((button) => {
            if (button.disabled || !button.checkVisibility({ visibilityProperty: true })) return false;
            const label = (button.getAttribute('aria-label') || button.innerText).replace(/\s+/g, ' ').trim();
            const kind = button.getAttribute('aria-haspopup');
            const search = label === 'Search' || label.startsWith('Search sites');
            const keys = label === 'Keyboard shortcuts and help';
            if (!kind && !search && !keys && !named.some((name) => label.startsWith(name))) return false;
            const look = kind + button.className + label.split(' ').slice(0, 2).join(' ');
            if (seen.has(look)) return false;
            // Rows of one list open the same sheet: three of them are enough.
            const list = button.closest('li') && 'li' + button.className;
            if (list && (rows[list] = (rows[list] ?? 0) + 1) > 3) return false;
            seen.add(look);
            button.dataset.opener = String(seen.size);
            button.dataset.openerLabel = label.slice(0, 40);
            return true;
        })
        .map((button) => ({ mark: button.dataset.opener, label: button.dataset.openerLabel }));
}

export const SHARED = /^(Search|Keyboard shortcuts|More$|.*account|Switch (team|project))/i;

export async function setView(tab, view) {
    await tab.send('Emulation.setDeviceMetricsOverride', {
        width: view.width,
        height: view.height,
        deviceScaleFactor: view.ratio ?? 1,
        mobile: false,
    });
    await tab.send('Emulation.setTouchEmulationEnabled', { enabled: Boolean(view.touch), maxTouchPoints: 5 });
}

/** Presses a button that `markOpeners` marked. Returns whether something opened. */
export const openWith = (tab, mark) =>
    tab.evaluate(`(async () => {
        const button = document.querySelector('[data-opener="${mark}"]');
        if (!button) return false;
        document.documentElement.dataset.input = 'pointer';
        button.scrollIntoView({ block: 'center' });
        await new Promise((r) => setTimeout(r, 60));
        button.click();
        await new Promise((r) => setTimeout(r, 350));
        return Boolean(document.querySelector('dialog[open], [role=menu], [role=listbox]'));
    })()`);

export const closeAll = (tab) =>
    tab.evaluate(`(async () => {
        for (let i = 0; i < 4; i++) {
            const top = document.querySelector('dialog[open]') ?? document.querySelector('[role=menu], [role=listbox]');
            if (!top) return;
            if (top.matches('dialog')) top.dispatchEvent(new Event('cancel', { cancelable: true }));
            else (top.contains(document.activeElement) ? document.activeElement : top).dispatchEvent(
                new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }),
            );
            await new Promise((r) => setTimeout(r, 280));
        }
    })()`);

/**
 * The facts of one page at each width, from one load of it, and what broke on the way. `errors` fills up while the
 * page runs: an error takes the page away, and an empty page has nothing out of place.
 */
export async function lookAt(tab, page, options) {
    const seen = await readAt(tab, page, options);
    // The next page begins at the first width, also after one that broke.
    if (options.views.length > 1) await setView(tab, options.views[0]);
    return seen;
}

async function readAt(tab, page, { views, dialogs = false, errors = [], picture = async () => {} }) {
    const looks = [];
    const broken = (view, state) => ({
        looks,
        problems: [{ page: page.name, state, view: view.name, detail: errors[0] ?? `nothing to see at ${view.name}` }],
    });
    /** Reads what is there. False when the page is gone. */
    const read = async (view, state) => {
        const facts = errors.length ? [] : await tab.evaluate(`(${String(readLook)})()`);
        for (const fact of facts) looks.push({ page: page.name, state, view: view.name, ...fact });
        return facts.length > 0 && !errors.length;
    };
    for (const [index, view] of views.entries()) {
        if (index > 0) {
            await setView(tab, view);
            await tab.evaluate('new Promise((r) => setTimeout(r, 150))');
        }
        await picture('', view);
        if (!(await read(view, ''))) return broken(view, '');
        // A dialog that the page came with covers the rest of it.
        if (!dialogs || (await tab.evaluate(`Boolean(document.querySelector('dialog[open]'))`))) continue;
        const openers = await tab.evaluate(`(${String(markOpeners)})(${JSON.stringify(page.open ?? [])})`);
        for (const { mark, label } of openers) {
            // What every page has (search, account, the More sheet) is opened once, on the overview.
            if (SHARED.test(label) && page.name !== 'overview') continue;
            const opened = await openWith(tab, mark);
            if (errors.length) return broken(view, label);
            if (!opened) continue;
            await picture(label, view);
            if (!(await read(view, label))) return broken(view, label);
            await closeAll(tab);
            if (errors.length) return broken(view, label);
        }
    }
    return { looks, problems: [] };
}

/** The two widths that --look reads, wide first. Throws when somebody asks for another one. */
export function lookWidths(views, asked) {
    const widths = ['1440', '390'];
    const other = (asked ?? []).filter((name) => !widths.includes(name));
    if (other.length) throw new Error(`--look reads ${widths.join(' and ')} px only, not ${other.join(', ')}.`);
    return widths
        .filter((name) => !asked || asked.includes(name))
        .map((name) => views.find((view) => view.name === name));
}

/** The pages to open. Throws when none is left, because a check of nothing finds nothing. */
export function pagesToCheck(all, { page, look = false, every = false }) {
    /** Three states of each kind of page are enough to see its look. */
    const kinds = {};
    const inSample = ({ name }) => {
        const kind = name.split('-').slice(0, 2).join('-');
        kinds[kind] = (kinds[kind] ?? 0) + 1;
        return kinds[kind] <= 3;
    };
    const chosen = all.filter((one) => (page ? new RegExp(page).test(one.name) : !look || every || inSample(one)));
    if (!chosen.length) throw new Error(`No page is called ${page}. The names are in scripts/responsive/pages.mjs.`);
    return chosen;
}
