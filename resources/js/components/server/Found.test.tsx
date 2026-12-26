// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vite-plus/test';

import { foundTitle, whatHappens } from '@/lib/foundPrograms';
import type { FoundProgram, ServerDetail } from '@/types/models';

import { FoundQuestion } from './Found';

const sent = vi.hoisted(() => ({ post: vi.fn(), delete: vi.fn() }));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    useForm: (data: object) => {
        let change = (all: object) => all;
        return {
            data,
            errors: {},
            processing: false,
            transform: (next: typeof change) => (change = next),
            post: (url: string) => sent.post(url, change(data)),
            delete: sent.delete,
        };
    },
}));

const mysql: FoundProgram = { name: 'mysql', kind: 'database', running: true, ports: [3306], effect: 'closed' };
const nginx: FoundProgram = { name: 'nginx', kind: 'web', running: true, ports: [443, 80], effect: 'replaced' };

function show(role: 'app_database' | 'database', ...programs: FoundProgram[]) {
    const box = document.body.appendChild(document.createElement('div'));
    const server = {
        id: 'one',
        role,
        programs: [{ kind: 'postgresql', version: '18', state: 'installing' }],
        found: { asks: true, programs },
    } as unknown as ServerDetail;
    act(() => createRoot(box).render(<FoundQuestion server={server} />));
    const answers = [...box.querySelectorAll<HTMLInputElement>('input[type=radio]')];
    return {
        box,
        answers,
        suggested: () => box.querySelector('label:has(input:checked)')?.textContent,
        send: () => act(() => box.querySelector<HTMLButtonElement>('button[type=submit]')!.click()),
    };
}

it('says what happens to each program in plain words', () => {
    expect(foundTitle([mysql])).toBe('MySQL runs here already');
    expect(foundTitle([nginx, mysql])).toBe('Nginx and MySQL run here already');
    expect(whatHappens(mysql)).toContain('The new firewall closes port 3306');
    expect(whatHappens(nginx)).toBe(
        'Its sites stop. Sokmo writes its own settings, and keeps yours as nginx.conf.before-sokmo.',
    );
    expect(whatHappens({ ...nginx, effect: 'closed' })).toContain('its sites go offline');
    expect(whatHappens({ ...mysql, ports: [], effect: 'stays' })).toContain('as now');
});

it('names the port that is in the way, and what needs it', () => {
    const proxy: FoundProgram = { name: 'haproxy', kind: 'other', running: true, ports: [443], effect: 'in_the_way' };
    expect(whatHappens({ ...proxy, blocks: [443] })).toBe('It has port 443, which the web server of Sokmo needs.');
    // Only its own server reaches it.
    expect(whatHappens({ ...proxy, ports: [], blocks: [5432] })).toBe('It has port 5432, which PostgreSQL needs.');
    expect(whatHappens({ ...proxy, ports: [80, 443, 5432], blocks: [80, 443, 5432] })).toBe(
        'It has the ports 80 and 443, which the web server of Sokmo needs, and port 5432, which PostgreSQL needs.',
    );
    expect(whatHappens({ ...mysql, name: 'postgresql', ports: [5432], effect: 'in_the_way' })).toBe(
        'Sokmo does not take over a database, so this server cannot be set up.',
    );
});

it('marks the program that started after the last answer', () => {
    const page = show('app_database', mysql, { ...nginx, new: true });
    const rows = [...page.box.querySelectorAll('li')].map((row) => row.textContent);
    expect(rows[0]).not.toContain('New');
    expect(rows[1]).toContain('NginxNew');
});

it('suggests PostgreSQL beside an old MySQL, and sends what the person saw', () => {
    const page = show('database', mysql);
    expect(page.suggested()).toContain('Add PostgreSQL 18');
    expect(page.suggested()).toContain('Suggested');
    page.send();
    expect(sent.post).toHaveBeenCalledWith('/servers/one/found', { seen: ['mysql'], again: false });
});

it('suggests another server where sites would stop', () => {
    const page = show('app_database', nginx, mysql);
    expect(page.suggested()).toContain('Use another server');
    page.send();
    expect(sent.delete).toHaveBeenCalledWith('/servers/one/found');
});

it('looks again when a program that was in the way is gone', () => {
    const page = show('app_database', { ...nginx, effect: 'in_the_way' });
    act(() => page.answers[0].click());
    expect(page.suggested()).toContain('Check again');
    page.send();
    expect(sent.post).toHaveBeenLastCalledWith('/servers/one/found', { seen: ['nginx'], again: true });
});
