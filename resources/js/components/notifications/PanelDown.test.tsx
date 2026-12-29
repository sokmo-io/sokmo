// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import type { Heartbeat } from '@/types/models';

import { ChannelMark } from './ChannelMark';
import { PanelDown } from './PanelDown';

const put = vi.hoisted(() => vi.fn());
vi.mock('@inertiajs/react', async () => {
    const { useState } = await import('react');
    return {
        router: { delete: vi.fn() },
        useForm: (start: { url: string }) => {
            const [data, setAll] = useState(start);
            const [errors, setErrors] = useState<{ url?: string }>({});
            return {
                data,
                errors,
                processing: false,
                setData: (key: 'url', value: string) => setAll({ [key]: value }),
                setError: (key: 'url', value: string) => setErrors({ [key]: value }),
                clearErrors: () => setErrors({}),
                reset: () => setAll(start),
                put,
            };
        },
    };
});

let root: Root;
let box: HTMLElement;
beforeEach(() => {
    Object.assign(HTMLDialogElement.prototype, {
        showModal(this: HTMLDialogElement) {
            this.open = true;
        },
        close(this: HTMLDialogElement) {
            this.open = false;
        },
    });
    box = document.body.appendChild(document.createElement('div'));
    root = createRoot(box);
});
afterEach(() => {
    act(() => root.unmount());
    box.remove();
    put.mockReset();
});

const off: Heartbeat = { host: null, last_ok_at: null, failing_since: null, error: null };
const at = '2026-12-27T10:00:00Z';
const show = (heartbeat: Heartbeat) => act(() => root.render(<PanelDown heartbeat={heartbeat} />));
const press = (label: string) =>
    act(() => [...box.querySelectorAll('button')].find((button) => button.textContent === label)!.click());

it('is one row until somebody sets it up, and then says how', () => {
    show(off);
    expect(box.textContent).toContain('Get told when Sokmo is down');
    expect(box.querySelector('input')).toBeNull();
    press('Set up');
    expect(box.querySelectorAll('form li')).toHaveLength(3);
    expect(box.querySelector<HTMLAnchorElement>('form a')!.href).toBe('https://healthchecks.io/');
    press('Turn on');
    expect(put).not.toHaveBeenCalled();
    expect(box.textContent).toContain('Paste the full address');
});

it('says how the calls go', () => {
    show({ ...off, host: 'hc-ping.com' });
    expect(box.textContent).toContain('Waiting');
    show({ ...off, host: 'hc-ping.com', last_ok_at: at });
    expect(box.textContent).toContain('Works');
    show({ ...off, host: 'hc-ping.com', last_ok_at: at, failing_since: at, error: 'It answered 404.' });
    expect(box.textContent).toContain('Failing');
    expect(box.textContent).toContain('has had no successful ping since');
    expect(box.textContent).toContain('It answered 404.');
    expect([...box.querySelectorAll('button')].map((button) => button.textContent)).toEqual(['Turn off', 'Change']);
    press('Change');
    expect(box.textContent).toContain('The new address replaces hc-ping.com. Pause the old check');
});

it('shows why Sokmo held back a ping without blaming the other service', () => {
    const error =
        'Sokmo held back the ping because sokmo-maintenance does not run. See why on the panel server with: sudo journalctl -u sokmo-maintenance -n 50';
    show({ host: 'ping.example.com', last_ok_at: at, failing_since: at, error });
    expect(box.textContent).toContain('Failing');
    expect(box.textContent).toContain('ping.example.com');
    expect(box.textContent).toContain(error);
    expect(box.textContent).not.toContain('does not accept');
});

it('gives only brands their own colours', () => {
    const mark = (type: 'telegram' | 'discord' | 'webhook') => {
        act(() => root.render(<ChannelMark type={type} />));
        return box.querySelector('svg')!.getAttribute('class') ?? '';
    };
    expect(mark('telegram')).toContain('#26a5e4');
    expect(mark('discord')).toContain('#5865f2');
    expect(mark('webhook')).not.toContain('#');
});
