// @vitest-environment happy-dom
import {
    HttpCancelledError,
    HttpResponseError,
    type HttpRequestConfig,
    type HttpResponse,
    type PendingVisit,
} from '@inertiajs/core';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';

import { markPoll, teamClient, useShownTeam } from './shownTeam';

function Page({ team }: { team?: string }) {
    useShownTeam(team);
    return null;
}

const ok: HttpResponse = { status: 200, data: '{}', headers: {} };
const refused = new HttpResponseError(
    'Conflict',
    { status: 409, data: '{}', headers: { 'x-inertia-location': '/' } },
    '/agents',
);
const request = vi.fn<(config: HttpRequestConfig) => Promise<HttpResponse>>();
const assign = vi.fn();
const replace = vi.fn();
const client = teamClient({ request });
const sent = () => request.mock.lastCall![0].headers;

let root: Root;
const show = (team?: string) => act(() => root.render(<Page team={team} />));

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.spyOn(window.location, 'assign').mockImplementation(assign);
    vi.spyOn(window.location, 'replace').mockImplementation(replace);
    root = createRoot(document.createElement('div'));
    request.mockResolvedValue(ok);
});
afterEach(() => {
    act(() => root.unmount());
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    vi.clearAllMocks();
});

it('says which team the page shows with everything that changes something', async () => {
    show('studio');
    await client.request({ method: 'post', url: '/projects', headers: { Accept: 'application/json' } });
    expect(sent()).toEqual({ Accept: 'application/json', 'X-Sokmo-Team': 'studio' });
    await client.request({ method: 'get', url: '/projects' });
    expect(sent()).toBeUndefined();

    // The same address again, after another device switched.
    show('client');
    await client.request({ method: 'delete', url: '/sites/1' });
    expect(sent()).toEqual({ 'X-Sokmo-Team': 'client' });

    // A page outside the panel, such as the one to sign in.
    act(() => root.render(null));
    await client.request({ method: 'post', url: '/login' });
    expect(sent()).toBeUndefined();
});

it.each([
    ['Sites/Show', '/sites/shop/logs', 'tab,head,site,database_host,app_output'],
    ['Settings/Appearance', '/settings/appearance', 'look'],
])('leaves deliberate partial visits to %s alone', async (component, url, only) => {
    show('studio');
    const headers = { 'X-Inertia': true, 'X-Inertia-Partial-Component': component, 'X-Inertia-Partial-Data': only };
    await client.request({ method: 'get', url, headers });
    expect(sent()).toEqual(headers);
});

it('names the team on polls only while a team is on screen', async () => {
    const headers = {
        'X-Inertia': true,
        'X-Sokmo-Poll': 'true',
        'X-Inertia-Partial-Component': 'Servers/Index',
        'X-Inertia-Partial-Data': 'sites,servers,fleet',
        'X-Sokmo-Since': '2026-12-22T10:00:00Z',
    };
    const poll = { method: 'get', url: '/servers', headers } as const;
    show();
    await client.request(poll);
    expect(sent()).toEqual(headers);

    show('studio');
    await client.request(poll);
    expect(sent()).toEqual({ ...headers, 'X-Sokmo-Team': 'studio' });
    await client.request({ method: 'get', url: '/servers/one', headers: { 'X-Inertia': true } });
    expect(sent()).toEqual({ 'X-Inertia': true });

    show('client');
    await client.request(poll);
    expect(sent()).toEqual({ ...headers, 'X-Sokmo-Team': 'client' });
});

it('opens the panel again when another device switched the team', async () => {
    show('studio');
    request.mockRejectedValue(refused);
    await expect(client.request({ method: 'post', url: '/servers' })).rejects.toBeInstanceOf(HttpCancelledError);
    expect(assign).toHaveBeenCalledWith('/');

    // Inertia's own visits follow the address by themselves.
    assign.mockClear();
    await expect(client.request({ method: 'post', url: '/projects', headers: { 'X-Inertia': 'true' } })).rejects.toBe(
        refused,
    );
    expect(assign).not.toHaveBeenCalled();
});

it('loads the panel again once when polls find another team', async () => {
    show('studio');
    request.mockRejectedValue(refused);
    const poll = {
        method: 'get',
        url: '/servers',
        headers: { 'X-Inertia': true, 'X-Inertia-Partial-Component': 'Servers/Index', 'X-Sokmo-Poll': 'true' },
    } as const;
    await expect(client.request(poll)).rejects.toBeInstanceOf(HttpCancelledError);
    await expect(client.request(poll)).rejects.toBeInstanceOf(HttpCancelledError);
    expect(replace).toHaveBeenCalledExactlyOnceWith('/');
    expect(document.body.hidden).toBe(true);
    document.body.hidden = false;
});

it('names a poll of the page as one', () => {
    const visit = { headers: { 'X-Sokmo-Since': 'now' } } as unknown as PendingVisit;
    markPoll(visit);
    expect(visit.headers).toEqual({ 'X-Sokmo-Since': 'now', 'X-Sokmo-Poll': 'true' });
});

it('drops a late answer after another team opens at the same address', async () => {
    show('studio');
    const pending = Promise.withResolvers<HttpResponse>();
    request.mockReturnValueOnce(pending.promise);
    const answer = client.request({
        method: 'get',
        url: '/servers',
        headers: { 'X-Inertia': true, 'X-Inertia-Partial-Component': 'Servers/Index', 'X-Sokmo-Poll': 'true' },
    });
    show('client');
    pending.resolve(ok);
    await expect(answer).rejects.toBeInstanceOf(HttpCancelledError);
});
