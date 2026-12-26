// @vitest-environment happy-dom
import { act, useState } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

// How the look check goes through a page (docs/responsive.md), with this document in place of a browser.
import { lookAt, lookWidths, pagesToCheck, type Tab } from '../../../scripts/responsive/visit.mjs';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const views = [
    { name: '1440', width: 1440, height: 900 },
    { name: '390', width: 390, height: 844 },
];
let root: Root;
let width = 0;
let draw: () => void;
const errors: string[] = [];
const tab: Tab = {
    async send(_, params) {
        if (!params.width) return;
        width = params.width;
        act(draw);
    },
    evaluate: async (expression) => {
        let answer: unknown;
        await act(async () => {
            // The check sends its functions to the browser as text.
            // oxlint-disable-next-line no-eval
            answer = await (0, eval)(expression);
        });
        return answer;
    },
};
const look = async (page: () => React.ReactNode, more = {}) => {
    width = 1440;
    draw = () => root.render(page());
    act(draw);
    return lookAt(tab, { name: 'example' }, { views, errors, ...more });
};

beforeEach(() => {
    errors.length = 0;
    document.body.innerHTML = '<div></div>';
    root = createRoot(document.body.firstElementChild!);
    Element.prototype.checkVisibility = () => true;
    Element.prototype.scrollIntoView = () => {};
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 400, 30));
    vi.spyOn(Range.prototype, 'getClientRects').mockReturnValue([new DOMRect(0, 0, 100, 18)] as unknown as DOMRectList);
});
afterEach(() => {
    act(() => root.unmount());
    vi.restoreAllMocks();
});

/** A button that opens a dialog. */
function Opener({ name }: { name: string }) {
    const [open, setOpen] = useState(false);
    return (
        <>
            <button type="button" aria-haspopup="dialog" className={name} onClick={() => setOpen(true)}>
                {name}
            </button>
            {open && (
                <dialog open ref={(el) => el?.addEventListener('cancel', () => setOpen(false))}>
                    <h2>{name}</h2>
                </dialog>
            )}
        </>
    );
}

it('opens at each width what is there at that width', async () => {
    const { looks, problems } = await look(
        () => (
            <main>
                <h1>Notifications</h1>
                {width < 640 ? <Opener key="phone" name="Channel" /> : <Opener key="desk" name="Routing" />}
            </main>
        ),
        { dialogs: true },
    );
    expect(problems).toEqual([]);
    const opened = looks.filter(({ fact }) => fact === 'dialog: width').map(({ view, state }) => `${state} at ${view}`);
    expect(opened).toEqual(['Routing at 1440', 'Channel at 390']);
});

it('fails for a page that is gone at the second width, and leaves the first width for the next page', async () => {
    const { problems } = await look(
        () =>
            width > 640 && (
                <main>
                    <h1>Sites</h1>
                </main>
            ),
    );
    expect(problems).toEqual([{ page: 'example', state: '', view: '390', detail: 'nothing to see at 390' }]);
    expect(width).toBe(1440);
});

it('says the error of a page that breaks when something opens', async () => {
    const { problems } = await look(
        () => (
            <main>
                <h1>Sites</h1>
                <button type="button" aria-haspopup="dialog" onClick={() => errors.push('TypeError: no rows')}>
                    Rows
                </button>
            </main>
        ),
        { dialogs: true },
    );
    expect(problems).toEqual([{ page: 'example', state: 'Rows', view: '1440', detail: 'TypeError: no rows' }]);
});

it('does not take an empty choice for a good answer', () => {
    expect(lookWidths(views).map(({ name }) => name)).toEqual(['1440', '390']);
    expect(lookWidths(views, ['390']).map(({ name }) => name)).toEqual(['390']);
    expect(() => lookWidths(views, ['320'])).toThrow('--look reads 1440 and 390 px only, not 320.');

    const pages = ['sites', 'site-a-1', 'site-a-2', 'site-a-3', 'site-a-4'].map((name) => ({ name }));
    expect(pagesToCheck(pages, { look: true })).toHaveLength(4);
    expect(pagesToCheck(pages, { look: true, every: true })).toHaveLength(5);
    expect(() => pagesToCheck(pages, { page: 'nowhere' })).toThrow('No page is called nowhere.');
});
