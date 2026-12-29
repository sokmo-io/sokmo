import type { IconSource } from '@/components/Icon';
import { Trash } from '@/components/icons';

export interface Reason {
    icon: IconSource;
    text: string;
    /** It changes the ways to sign in, so the question must not offer to set one up. */
    signIn?: true;
    /** A new passkey is saved after the answer, and the browser asks for that one in the same way. */
    newPasskey?: true;
}

type Rule = [method: string, address: RegExp, icon: IconSource, text: string];

/** What a person is about to do, for the question before it. The first rule that fits counts. */
const RULES: Rule[] = [
    ['post', /^\/sites\/[^/]+\/environment(\/import)?$/, 'env', 'Change what the app’s .env holds'],
    ['put', /^\/backup-plans$/, Trash, 'Keep backups for a shorter time'],
    ['post', /^\/sites\/[^/]+\/environment\/reveal$/, 'env', 'Show a hidden value'],
    ['post', /^\/sites\/[^/]+\/environment\/settings$/, 'env', 'Change sensitive settings of the app'],
    ['post', /^\/sites\/[^/]+\/database\/password$/, 'database', 'Give the app a new database password'],
    ['post', /^\/sites\/[^/]+\/database\/password\/\d+\/retry$/, 'database', 'Put the old database password back'],
    ['post', /^\/sites\/[^/]+\/database\/logins$/, 'database', 'Add a login for the database'],
    ['delete', /^\/sites\/[^/]+$/, Trash, 'Remove a site'],
    ['delete', /^\/sites\/[^/]+\/redis$/, Trash, 'Remove Redis from a site'],
    ['delete', /^\/servers\/[^/]+$/, Trash, 'Remove a server'],
    ['post', /^\/servers\/(droplets|[^/]+\/droplet)$/, 'server', 'Create a server'],
    ['post', /^\/server-pairs$/, 'server', 'Create two servers'],
    ['put', /^\/digitalocean$/, 'token', 'Save the DigitalOcean token'],
    ['delete', /^\/digitalocean$/, Trash, 'Remove the DigitalOcean token'],
    ['post', /\/(ssh-keys|root-keys)(\/claim)?$/, 'token', 'Give an SSH key access'],
    ['delete', /^\/backups\/[^/]+$/, Trash, 'Delete a backup'],
    ['post', /^\/restores\/[^/]+\/switch$/, 'database', 'Switch to the restored database'],
    ['delete', /^\/restores\/[^/]+$/, Trash, 'Remove a restored database'],
    ['post', /^\/backups\/key$/, 'token', 'Download the backup key'],
    ['post', /^\/sites\/[^/]+\/app-key\/file$/, 'token', 'Download the app key'],
    ['post', /^\/agents\/tokens$/, 'token', 'Create an access token'],
    ['post', /^\/settings\/team\/invitations/, 'team', 'Invite somebody to the team'],
    ['put', /^\/settings\/team\/members\//, 'team', 'Change what a person may do'],
    ['delete', /^\/settings\/team\/members\//, 'team', 'Remove a person from the team'],
    ['post', /^\/settings\/about\/update$/, 'refresh', 'Update the panel'],
];

export function confirmReason(method: string, address: string, data?: unknown): Reason {
    const where = new URL(address, 'http://panel').pathname;
    if (/^\/sites\/[^/]+\/database\/login$/.test(where)) {
        const copy = (data as { purpose?: string } | undefined)?.purpose === 'copy';
        return { icon: 'database', text: copy ? 'Copy the database login' : 'Show the database password' };
    }
    if (where === '/settings/security/passkeys/options') {
        return { icon: 'token', text: 'Add a passkey', signIn: true, newPasskey: true };
    }
    if (/^\/settings\/(two-factor|security\/passkeys)/.test(where)) {
        return { icon: 'https', text: 'Change how you sign in', signIn: true };
    }
    const rule = RULES.find(([verb, at]) => (!verb || verb === method.toLowerCase()) && at.test(where));
    return rule ? { icon: rule[2], text: rule[3] } : { icon: 'https', text: 'Continue with a sensitive action' };
}
