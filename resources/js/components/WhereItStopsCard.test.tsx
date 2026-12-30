// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vite-plus/test';

import { WhatTheAppSays } from '@/components/WhatTheAppSays';
import { WhereItStopsCard } from '@/components/WhereItStopsCard';
import { siteDetail } from '@/lib/siteTesting';
import type { StopPart, WhereItStops } from '@/types/models';

vi.mock('@inertiajs/react', () => ({
    Link: ({ href, children }: { href: string; children: React.ReactNode }) => <a href={href}>{children}</a>,
}));

const now = () => new Date().toISOString();
const part = (kind: StopPart['kind'], more: Partial<StopPart> = {}): StopPart => ({
    kind,
    state: 'ok',
    fact: 'It works',
    since: null,
    line: 'ok',
    cut: null,
    ...more,
});
const stops = (more: Partial<WhereItStops> = {}): WhereItStops => ({
    asked_at: now(),
    silence: null,
    web_server: 'Nginx',
    parts: [part('visitors'), part('web_server'), part('app'), part('database')],
    reason: null,
    server: { id: 'w', name: 'shop-web-1' },
    room: { cpu_percent: 18, mem_used_percent: 61, disk_used_percent: null, at: now() },
    database_server: null,
    database_elsewhere: false,
    log_read: true,
    log_whole: true,
    said: null,
    ...more,
});
const site = siteDetail({ server_id: 'w', server_name: 'shop-web-1' });

let root: Root;
let box: HTMLElement;
beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    box = document.body.appendChild(document.createElement('div'));
    root = createRoot(box);
});
afterEach(() => {
    act(() => root.unmount());
    box.remove();
    vi.unstubAllGlobals();
    vi.useRealTimers();
});
const show = (node: React.ReactNode) => {
    act(() => root.render(node));
    return box.textContent.replaceAll('\u00a0', ' ');
};
const frames = () => box.querySelectorAll('[data-frame]').length;

describe('the picture of where a site stops', () => {
    it('breaks the line between two parts, in words too', () => {
        const text = show(
            <WhereItStopsCard
                stops={stops({
                    parts: [
                        part('visitors'),
                        part('web_server'),
                        part('app', { state: 'bad', fact: 'It answers with error 500' }),
                        part('database', { line: 'bad', cut: 'Login refused' }),
                    ],
                })}
                site={site}
                hasDatabase
            />,
        );
        expect(text).toContain('Problem: It answers with error 500.');
        expect(text).toContain('It stops here: Login refused');
        expect(text).toContain('CPU 18% · memory 61%');
        expect(text).not.toContain('disk');
        expect(box.querySelectorAll('[data-cross]')).toHaveLength(1);
        expect(frames()).toBe(1);
    });

    it('says the age of a reading that gets old while the page is open', () => {
        vi.useFakeTimers({ toFake: ['Date'] });
        expect(show(<WhereItStopsCard stops={stops()} site={site} hasDatabase />)).not.toContain('memory 61%, ');
        vi.setSystemTime(Date.now() + 11 * 60_000);
        act(() => void document.dispatchEvent(new Event('visibilitychange')));
        expect(box.textContent).toContain('memory 61%, 11');
    });

    it('draws a database on another server in a frame of its own, and one elsewhere in none', () => {
        const text = show(
            <WhereItStopsCard
                stops={stops({ database_server: { id: 'd', name: 'shop-db-1' } })}
                site={site}
                hasDatabase
            />,
        );
        expect(text).toContain('shop-db-1');
        expect(frames()).toBe(2);
        show(<WhereItStopsCard stops={stops({ database_elsewhere: true })} site={site} hasDatabase />);
        expect(frames()).toBe(1);
    });

    it('has the parts of the site while the server is asked, and says nothing about them', () => {
        const text = show(<WhereItStopsCard stops={undefined} site={site} hasDatabase={false} />);
        expect(text).toContain('asking the server');
        expect(text).toContain('Web server');
        expect(text).not.toContain('Database');
        expect(text).not.toContain('Works');
    });

    it('says why the server gave no facts', () => {
        const silent = stops({ asked_at: null, silence: 'old_agent' });
        const text = show(<WhereItStopsCard stops={silent} site={site} hasDatabase checkedAt={now()} />);
        expect(text).toContain('last check just now');
        expect(text).toContain('agent 0.15.0');
    });
});

describe('what the app says', () => {
    const said = { line: 'Out of memory', count: 38, more: false, first: '2026-12-24T06:00:00Z', last: now() };
    const card = (more: Partial<WhereItStops>) => show(<WhatTheAppSays stops={stops(more)} onOpenLog={() => {}} />);

    it('shows the newest error and how often it came', () => {
        const text = card({ said });
        expect(text).toContain('38 times');
        expect(text).toContain('Out of memory');
        expect(text).toContain('First ');
        expect(card({ said: { ...said, count: 1 } })).toContain('1 time');
        expect(card({ said: { ...said, count: 2000, more: true, first: null } })).toContain('2,000+ times');
    });

    it('tells an empty log from one that it could not read', () => {
        expect(card({})).toContain('No error found in its log since the site went down.');
        expect(card({ log_whole: false })).toContain('No error found in its log of the last 24 hours.');
        expect(card({ log_read: false })).toContain('could not read');
        // It stopped before it was through, so an older error can be there.
        for (const log_whole of [true, false]) {
            const cut = card({ log_whole, log_cut: true });
            expect(cut).toContain('No error found in the newest part of its log. Older errors can be there.');
        }
    });
});
