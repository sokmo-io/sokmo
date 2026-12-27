// @vitest-environment happy-dom
import { act, useState } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { savedFrontend, type FoundFrontend, type FrontendDraft } from '@/lib/buildFrontend';
import type { SiteFrontend } from '@/types/models';

import { BuildFrontend } from './BuildFrontend';

const app: FoundFrontend = {
    state: 'found',
    library: 'vue',
    node: {
        choice: null,
        automatic: '24',
        asked: { text: '24', file: '.nvmrc' },
        lines: [
            { version: '26', until: '2029-04-30' },
            { version: '24', until: '2028-04-30' },
            { version: '22', until: '2027-04-30' },
        ],
    },
    manager: { choice: null, automatic: 'npm', file: 'package-lock.json' },
    managers: (['npm', 'pnpm', 'yarn', 'bun'] as const).map((name) => ({
        name,
        lock: name === 'npm' ? 'package-lock.json' : null,
        writes: `${name}.lock`,
        install: name === 'npm' ? 'npm ci' : `${name} install`,
        build: `${name} run build`,
    })),
    install: { value: null, custom: false },
    build: { value: null, custom: false },
};

let root: Root;
let draft: FrontendDraft;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(() => {
    act(() => root.unmount());
    document.body.replaceChildren();
    vi.unstubAllGlobals();
});

function Page({ frontend, locked }: { frontend: SiteFrontend; locked: boolean }) {
    const [now, setNow] = useState(() => savedFrontend(frontend));
    draft = now;
    return <BuildFrontend frontend={frontend} draft={now} onChange={setNow} errors={{}} locked={locked} />;
}
const show = (frontend: SiteFrontend = app, locked = false) =>
    act(() => root.render(<Page frontend={frontend} locked={locked} />));
const card = () => document.querySelector('section')!;
const button = (name: string) =>
    [...document.querySelectorAll('button')].find((one) => one.textContent?.trim() === name);
const press = (name: string) => act(() => button(name)!.click());
const pick = (value: string) =>
    act(() => document.querySelector<HTMLInputElement>(`dialog[open] input[value="${value}"]`)!.click());
const commands = () => [...document.querySelectorAll('textarea')].map((field) => field.value);

it('shows what the code says, and where it says it', () => {
    show();
    expect(card().textContent).toContain('Vue, found in your code');
    expect(card().textContent).toContain('24From .nvmrc');
    expect(card().textContent).toContain('npmFrom package-lock.json');
    expect(commands()).toEqual(['npm ci', 'npm run build']);
});

it('changes the version and the package manager in a dialog, and the commands follow', () => {
    show();
    press('Change Node.js');
    expect(document.querySelector('dialog[open]')!.textContent).toContain('.nvmrc asks for 24.');
    expect(document.querySelector('dialog[open]')!.textContent).toContain(
        'The live site changes only when the next build works.',
    );
    pick('26');
    expect(draft.node).toBe('26');
    expect(card().textContent).toContain('26You chose it');
    pick('automatic');
    expect(draft.node).toBeNull();
    press('Done');
    press('Change Package manager');
    pick('pnpm');
    expect(draft.manager).toBe('pnpm');
    expect(commands()).toEqual(['pnpm install', 'pnpm run build']);
});

it('puts npm ci back with one press', () => {
    show({ ...app, install: { value: 'npm install', custom: true } });
    expect(card().textContent).toContain('npm ci is safer');
    press('Use npm ci');
    expect(commands()[0]).toBe('npm ci');
    expect(card().textContent).not.toContain('is safer');
});

it('shows a viewer the versions and no own command', () => {
    show({ ...app, install: { value: null, custom: true } }, true);
    expect(card().textContent).toContain('From .nvmrc');
    expect(document.querySelector('section button')).toBeNull();
    expect(commands()).toEqual(['', 'npm run build']);
    expect([...document.querySelectorAll('textarea')].every((field) => field.disabled)).toBe(true);
    expect(document.querySelector('textarea')!.placeholder).toBe('Only owners and admins see it');
});

it('says that GitHub gave no answer, and offers nothing then', () => {
    show({ state: 'unread' });
    expect(card().textContent).toContain('The next build reads it');
    expect(document.querySelector('textarea')).toBeNull();
});
