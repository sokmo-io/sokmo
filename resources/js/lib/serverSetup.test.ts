import { expect, test } from 'vite-plus/test';

import type { ProvisionStep, ServerDetail } from '@/types/models';

import { setupScreen, setupStop, type SetupScreen, type SetupStop } from './serverSetup';

const connection = { reported: true, active: true, host_changed: false, failures: [], checks: [], expires_at: '' };
const droplet = { state: 'active' };
const asks = { found: { asks: true, programs: [] } };
const server = (values: object) => ({ status: 'waiting', provision_step: 0, ...values }) as unknown as ServerDetail;

test.each<[string, object, boolean, SetupScreen | null]>([
    ['a new droplet', { droplet }, false, 'droplet'],
    [
        'a droplet whose command somebody runs',
        { droplet, connection: { ...connection, reported: false } },
        true,
        'connect',
    ],
    ['a droplet that reported', { droplet, connection }, false, 'access'],
    ['no report yet', { connection: { ...connection, reported: false } }, false, 'connect'],
    ['a check that failed', { connection: { ...connection, failures: ['No root'] }, ...asks }, false, 'connect'],
    ['its own address', { connection: { ...connection, confirmation: { own: true } } }, false, 'seen-address'],
    ['another address', { connection: { ...connection, confirmation: {} }, ...asks }, false, 'confirm-address'],
    ['programs from before', { connection, ...asks }, false, 'found'],
    ['everything known', { connection }, false, 'access'],
    ['an address that was typed in', {}, false, null],
    [
        'nobody would get in',
        { status: 'failed', provision_error: 'Setup stopped before changing SSH passwords. Sign in once.' },
        false,
        'access',
    ],
    ['another failure', { status: 'failed', provision_error: 'apt failed', connection }, false, null],
    ['in setup', { status: 'provisioning', connection, droplet }, false, null],
    ['ready', { status: 'ready' }, false, null],
])('%s', (_, values, byHand, screen) => {
    expect(setupScreen(server(values), byHand)).toBe(screen);
});

const restart = [{ restarts: true, status: 'failed' }] as ProvisionStep[];

test.each<[string, object, ProvisionStep[], SetupStop | null]>([
    ['it runs', { status: 'provisioning' }, [], null],
    [
        'no answer at the start',
        { provision_error: 'ssh: connect to host: Connection timed out' },
        restart,
        'unreachable',
    ],
    ['no answer later', { provision_step: 3, provision_error: 'Connection timed out' }, [], 'step'],
    ['the restart', { provision_step: 3, provision_error: 'It did not come back' }, restart, 'restart'],
    ['no reason', { provision_error: undefined }, [], 'step'],
])('a setup stops: %s', (_, values, steps, stop) => {
    expect(setupStop(server({ status: 'failed', ...values }), steps)).toBe(stop);
});
