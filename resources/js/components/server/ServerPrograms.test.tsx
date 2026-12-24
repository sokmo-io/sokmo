// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, expect, it, vi } from 'vite-plus/test';

import type { ServerPrograms as Programs, ServerShowPageProps } from '@/types/pages';

import { AddProgram, ServerPrograms } from './ServerPrograms';

const { post } = vi.hoisted(() => ({ post: vi.fn() }));
let sent: unknown;
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    usePoll: () => ({ start: vi.fn(), stop: vi.fn() }),
    useForm: () => ({
        errors: {},
        processing: false,
        transform: (change: () => unknown) => (sent = change()),
        post,
    }),
}));

const postgres: Programs['programs'][number] = {
    kind: 'postgresql',
    version: '18',
    state: 'ready',
    release: '18.1',
    running: true,
    connections: 27,
    max_connections: 100,
    until: '2030-11-14',
};
const mysql: Programs['programs'][number] = {
    ...postgres,
    kind: 'mysql',
    version: '9.7',
    release: '9.7.4',
    connections: 0,
    max_connections: 60,
    until: '2034-04-30',
};
const memory: NonNullable<Programs['memory']> = {
    total: 3891,
    kept: 614,
    sites: true,
    programs: [
        { kind: 'postgresql', now: 210, most: 900 },
        { kind: 'mysql', now: 220, most: 992 },
    ],
    offered: null,
};
const offer: NonNullable<Programs['offer']> = {
    kind: 'mysql',
    suggested: '9.7',
    versions: [
        { version: '9.7', until: '2034-04-30' },
        { version: '8.4', until: '2032-04-30' },
    ],
    refusal: null,
};
const installation: NonNullable<Programs['installation']> = {
    kind: 'mysql',
    version: '9.7',
    state: 'installing',
    error: null,
    log: [],
    started_at: new Date().toISOString(),
    finished_at: null,
};
const page = (known: Partial<Programs>) =>
    ({
        server: { id: 'one', name: 'app-1', role: 'app_database' },
        database_programs: { programs: [postgres], memory, offer: null, installation: null, ...known },
    }) as ServerShowPageProps;
const nothing = () => undefined;
const strip = (known: Partial<Programs>) => {
    const box = document.createElement('div');
    box.innerHTML = renderToStaticMarkup(<ServerPrograms page={page(known)} onAdd={nothing} />);
    return box;
};
const added = (known: Partial<Programs>) =>
    renderToStaticMarkup(<AddProgram page={page(known)} open={false} onOpen={nothing} />);

afterEach(() => {
    post.mockReset();
    sent = undefined;
    document.body.replaceChildren();
});

it('says nothing about a server with PostgreSQL alone', () => {
    expect(strip({ offer }).innerHTML).toBe('');
});

it('shows both programs beside each other, and words where a bar would be empty', () => {
    const text = strip({ programs: [postgres, mysql] }).textContent;
    expect(text).toContain('PostgreSQL 18.1');
    expect(text).toContain('MySQL 9.7.4');
    expect(text).toContain('27 of 100');
    expect(text).toContain('None open · 60 possible');
    expect(text).toContain('Apr 2034');
});

it('says that a program is stopped, and nothing about its connections then', () => {
    const card = strip({ programs: [postgres, { ...mysql, running: false }] }).querySelector(
        'article[aria-label="MySQL 9.7.4"]',
    )!;
    expect(card.textContent).toContain('Stopped');
    expect(card.textContent).not.toContain('Connections');
    expect(card.textContent?.replaceAll('\u00a0', ' ')).toContain('Memoryat most 1 GB');
});

it('marks a program that has almost no connection left', () => {
    const card = (connections: number) =>
        strip({ programs: [postgres, { ...mysql, connections }] }).querySelector('article[aria-label="MySQL 9.7.4"]')!
            .innerHTML;
    expect(card(57)).toContain('Almost all used');
    expect(card(30)).not.toContain('Almost all used');
});

it('tells how an installation goes once, not as a program that is there', () => {
    const box = strip({ programs: [postgres, { ...mysql, state: 'installing' }], installation });
    expect(box.textContent).toContain('Installing MySQL 9.7');
    expect(box.textContent).toContain('Your sites keep running.');
    expect(box.querySelector('article[aria-label="MySQL 9.7.4"]')).toBeNull();
});

it('keeps a failed installation for a day, with its reason and another try', () => {
    const failed = (hours: number): Partial<Programs> => ({
        offer,
        installation: {
            ...installation,
            state: 'failed',
            error: 'The server has too little disk space.',
            finished_at: new Date(Date.now() - hours * 3_600_000).toISOString(),
        },
    });
    expect(strip(failed(1)).textContent).toContain('MySQL 9.7 was not installed');
    expect(strip(failed(1)).textContent).toContain('The server has too little disk space.');
    expect(added(failed(1))).not.toContain('Can run here');
    expect(strip(failed(25)).innerHTML).toBe('');
    expect(added(failed(25))).toContain('Can run here beside PostgreSQL.');
});

it('gives the reason in place of the button when it cannot be added', () => {
    const html = added({ offer: { ...offer, refusal: 'MySQL has no packages for Arm servers.' } });
    expect(html).toContain('MySQL has no packages for Arm servers.');
    expect(html).not.toContain('<button');
});

it('adds the suggested version unless another is chosen', () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    const box = document.body.appendChild(document.createElement('div'));
    const root = createRoot(box);
    act(() => root.render(<AddProgram page={page({ offer })} open onOpen={nothing} />));
    const submit = () => act(() => box.querySelector('form')!.requestSubmit());
    submit();
    expect(sent).toEqual({ kind: 'mysql', version: '9.7' });
    act(() => box.querySelector<HTMLInputElement>('input[value="8.4"]')!.click());
    expect(box.querySelector('button[type="submit"]')?.textContent).toContain('Add MySQL 8.4');
    submit();
    expect(sent).toEqual({ kind: 'mysql', version: '8.4' });
    expect(post).toHaveBeenLastCalledWith('/servers/one/databases', expect.anything());
    act(() => root.unmount());
    vi.unstubAllGlobals();
});
