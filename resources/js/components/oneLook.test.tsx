// @vitest-environment happy-dom
import type { ReactNode } from 'react';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

// The check that opens every page (docs/responsive.md), here on one small page without a browser.
import { readLook } from '../../../scripts/responsive/look.mjs';
import { broken } from '../../../scripts/responsive/rule.mjs';

import { Card, CardBody, CardHeader } from './Card';
import type { Tone } from '@/lib/status';

import { GitHub } from './icons';
import { StatusMark } from './StatusLed';
import { IconTile } from './Tile';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

/** What Tailwind makes of the classes that the check reads. */
const css = `
    .plane { border: 1px solid rgb(60, 60, 60); border-radius: 8px }
    .text-title { font-size: 13px; font-weight: 600 }
    .border { border: 1px solid rgb(60, 60, 60) }
    .rounded-lg { border-radius: 8px }
    .rounded-full { border-radius: 999px }
`;
/** Where things stand, the first that fits. A child without a place of its own stands where its parent does. */
const places: [string, [number, number, number, number]][] = [
    ['main', [0, 0, 1000, 600]],
    ['.plane', [0, 0, 600, 200]],
    ['h2 svg', [17, 14, 16, 16]],
    ['h2', [17, 12, 300, 20]],
    ['.card-header', [1, 1, 598, 40]],
    ['[data-far]', [21, 60, 200, 18]],
    ['[data-text]', [17, 60, 200, 18]],
    ['.size-9 svg', [26, 109, 18, 18]],
    ['.size-9', [17, 100, 36, 36]],
    ['[data-state] svg', [17, 150, 12, 12]],
    ['[data-mark]', [17, 150, 12, 12]],
    ['[data-state]', [33, 147, 60, 18]],
];
function rect(el: Element): DOMRect {
    for (let at: Element | null = el; at; at = at.parentElement) {
        const place = places.find(([selector]) => at!.matches(selector))?.[1];
        if (place) return new DOMRect(...place);
    }
    return new DOMRect();
}

let root: Root;
beforeEach(() => {
    document.head.innerHTML = `<style>${css}</style>`;
    document.body.innerHTML = '<div></div>';
    root = createRoot(document.body.firstElementChild!);
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
        return rect(this);
    });
    Element.prototype.checkVisibility = () => true;
    vi.spyOn(Range.prototype, 'getClientRects').mockImplementation(function (this: Range) {
        return [rect(this.startContainer.parentElement!)] as unknown as DOMRectList;
    });
});
afterEach(() => {
    act(() => root.unmount());
    vi.restoreAllMocks();
});

/** What the check says about a page with one card. */
function left(children: ReactNode) {
    act(() =>
        root.render(
            <main>
                <Card>
                    <CardHeader icon="database" title="Backups" />
                    <CardBody>{children}</CardBody>
                </Card>
            </main>,
        ),
    );
    const facts = readLook().map((fact) => ({ ...fact, page: 'example', state: '', view: '1440' }));
    expect(facts.length).toBeGreaterThan(5);
    return broken(facts).map(({ fact, value }) => `${fact}: ${value}`);
}

const state = (word: string, tone: Tone) => (
    <p>
        <StatusMark tone={tone} size={12} />
        <span data-state="">{word}</span>
    </p>
);

it('passes for a page of shared components', () => {
    expect(
        left(
            <>
                <p data-text="">The last copy is safe.</p>
                <IconTile icon="database" />
                {state('Failed', 'bad')}
            </>,
        ),
    ).toEqual([]);
});

it('fails for a card with another margin', () => {
    const title = places.findIndex(([selector]) => selector === 'h2');
    const icon = places.findIndex(([selector]) => selector === 'h2 svg');
    const before = [places[title], places[icon]];
    places[title] = ['h2', [21, 12, 300, 20]];
    places[icon] = ['h2 svg', [21, 14, 16, 16]];
    expect(left(<p data-far="">Safe</p>)).toEqual(['card: margin: 20']);
    [places[title], places[icon]] = before;
});

it('fails for a round tile', () => {
    expect(left(<IconTile icon="database" className="rounded-full" />)).toEqual([
        'tile: size and corner: 36 px, round',
    ]);
});

it.each([
    ['Failed', 'ok', 'failed: StatusMark up'],
    ['Saved', 'bad', 'good: StatusMark failed'],
    ['Waiting', 'ok', 'waiting: StatusMark up'],
] as const)('fails for "%s" beside a mark for something else', (word, tone, said) => {
    expect(left(state(word, tone))).toEqual([`mark for ${said} 12 px`]);
});

it('fails for an icon that a page draws itself, also in a box of 24', () => {
    const own = (
        <p>
            <span data-state="">
                <svg viewBox="0 0 24 24" role="img">
                    <path d="M4 4l16 16" />
                </svg>
            </span>
        </p>
    );
    expect(left(own)).toEqual(['icon: drawn in place: its own drawing']);
});

it('lets the logo of a brand be drawn as it is', () => {
    expect(
        left(
            <p data-state="">
                <GitHub size={16} />
            </p>,
        ),
    ).toEqual([]);
});

it('wants 32 px in the foot of a dialog, where 26 px is enough in a card', () => {
    const button = (fact: string) => ({
        fact,
        value: '26',
        owners: [],
        example: 'Save',
        page: 'example',
        state: '',
        view: '1440',
    });
    expect(broken([button('button in a dialog foot: height'), button('button in a card: height')])).toEqual([
        expect.objectContaining({ fact: 'button in a dialog foot: height', wanted: '32 px' }),
    ]);
});

it('fails for a mark that a page draws itself', () => {
    const own = (
        <p>
            <span data-state="">
                <svg viewBox="0 0 12 12">
                    <path d="M2 2l8 8" />
                </svg>
            </span>
            <span data-state="">Failed</span>
        </p>
    );
    expect(left(own)).toContain('icon: drawn in place: its own drawing');
});
