import { expect, it } from 'vite-plus/test';

import { confirmReason } from './confirmReason';

it.each([
    ['post', '/sites/1/database/login', { purpose: 'copy' }, 'Copy the database login'],
    ['post', '/sites/1/database/password', {}, 'Give the app a new database password'],
    ['post', '/sites/1/database/password/2/retry', {}, 'Put the old database password back'],
    ['post', '/sites/1/database/logins', undefined, 'Add a login for the database'],
    ['post', '/sites/1/environment/reveal', undefined, 'Show a hidden value'],
    ['post', '/sites/1/environment', undefined, 'Change what the app’s .env holds'],
    ['post', '/sites/1/environment/import', undefined, 'Change what the app’s .env holds'],
    ['put', '/backup-plans', undefined, 'Keep backups for a shorter time'],
    ['post', '/sites/1/app-key/file', undefined, 'Download the app key'],
    ['delete', '/sites/1', undefined, 'Remove a site'],
    ['delete', 'http://panel.example.com/servers/1?force=1', undefined, 'Remove a server'],
    ['post', '/servers/droplets', undefined, 'Create a server'],
    ['post', '/servers/1/droplet', undefined, 'Create a server'],
    ['post', '/server-pairs', undefined, 'Create two servers'],
    ['put', '/digitalocean', undefined, 'Save the DigitalOcean token'],
    ['delete', '/digitalocean', undefined, 'Remove the DigitalOcean token'],
    ['post', '/servers/1/root-keys/claim', undefined, 'Give an SSH key access'],
    ['delete', '/settings/team/members/1', undefined, 'Remove a person from the team'],
    ['patch', '/settings/security/passkeys/1', undefined, 'Change how you sign in'],
    ['post', '/something/new', undefined, 'Continue with a sensitive action'],
])('%s %s', (method, address, data, text) => {
    expect(confirmReason(method, address, data).text).toBe(text);
});

it('knows that going on with an authenticator setup is about signing in', () => {
    expect(confirmReason('post', '/settings/two-factor/continue').signIn).toBe(true);
});
