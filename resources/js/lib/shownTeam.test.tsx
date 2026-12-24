// @vitest-environment happy-dom
import { HttpCancelledError, HttpResponseError, type HttpRequestConfig, type HttpResponse } from '@inertiajs/core';
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vite-plus/test';
import { teamClient, useShownTeam } from './shownTeam';

function Page({ team }: { team?: string }) {
    useShownTeam(team);
    return null;
}

const ok: HttpResponse = { status: 200, data: '{}', headers: {} };
const request = vi.fn<(config: HttpRequestConfig) => Promise<HttpResponse>>();
const assign = vi.fn();
const client = teamClient({ request });
const sent = () => request.mock.lastCall![0].headers;

let root: Root;
const show = (team?: string) => act(() => root.render(<Page team={team} />));

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    vi.spyOn(window.location, 'assign').mockImplementation(assign);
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

it('opens the panel again when another device switched the team', async () => {
    show('studio');
    const refused = new HttpResponseError(
        'Conflict',
        { status: 409, data: '{}', headers: { 'x-inertia-location': '/' } },
        '/agents',
    );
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
