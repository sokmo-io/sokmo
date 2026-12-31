/*
 * Every address of a guide that a page links to. Only what is online: `node scripts/check-guides.mjs` asks the website
 * for each page and each heading. The panel itself never does.
 */

/** `about` ends the sentence "Read the guide about …", for somebody who hears the link without its page. */
export const guides = {
    // An empty page: how to begin.
    'first-site': { at: 'empty-server-to-first-site/', about: 'the way from an empty server to a first site' },
    'connect-server': { at: 'connect-server/', about: 'connecting a server' },
    'create-site': { at: 'first-deploy/', about: 'creating a site' },
    'connect-github': { at: 'first-deploy/#connect-github', about: 'connecting GitHub' },
    'first-release': { at: 'first-deploy/#ship-the-first-release', about: 'the first release of a site' },
    'push-to-deploy': { at: 'push-to-deploy/', about: 'deploying with each push' },
    environment: { at: 'environment/', about: 'the environment of a site' },
    backups: { at: 'backups/', about: 'backups' },
    storage: { at: 'backups/#connect-a-bucket', about: 'connecting a bucket' },
    'status-pages': { at: 'status-pages/', about: 'status pages' },
    alerts: { at: 'server-at-night/#before-the-first-night', about: 'alerts' },
    'sokmo-down': { at: 'server-at-night/#get-told-when-sokmo-is-down', about: 'getting told when Sokmo is down' },
    'ai-clients': { at: 'agents-and-mcp/', about: 'connecting an AI client' },

    // Something does not work.
    'site-down': { at: 'server-at-night/#a-site-is-down', about: 'a site that is down' },
    'server-silent': {
        at: 'server-at-night/#the-server-does-not-answer',
        about: 'a server that does not answer',
    },
    'database-stopped': {
        at: 'server-at-night/#the-database-stopped',
        about: 'a database that does not answer',
    },
    'disk-full': { at: 'server-at-night/#the-disk-is-full', about: 'a full disk' },
    'failed-deploy': { at: 'rollbacks/#find-out-what-went-wrong', about: 'a deploy that failed' },
    'domain-not-live': { at: 'troubleshooting/#a-domain-is-not-live', about: 'a domain that is not live' },
    'connect-trouble': { at: 'troubleshooting/#connect-a-server', about: 'a server that does not connect' },
    'two-factor': { at: 'teams-and-sign-in/#turn-on-two-factor-sign-in', about: 'two-factor sign-in' },

    // A choice that is hard to undo.
    'server-roles': { at: 'server-roles/', about: 'the role of a server' },
    restore: { at: 'backups/#restore-a-backup', about: 'restoring a backup' },
    'restore-by-hand': { at: 'backups/#restore-by-hand', about: 'restoring a backup by hand' },
    'data-back': { at: 'backups/#put-the-data-back-into-your-app', about: 'putting restored data back into an app' },
    'delete-site': { at: 'first-deploy/#delete-a-site', about: 'deleting a site' },
    'leave-sokmo': { at: 'leave-sokmo/', about: 'what a server keeps without Sokmo' },
} as const satisfies Record<string, { at: string; about: string }>;

export type GuideName = keyof typeof guides;

export const guideHref = (name: GuideName) => `https://sokmo.io/docs/${guides[name].at}`;

const REPOSITORY = 'https://github.com/sokmo-io/sokmo/blob/main/docs';

/** For whoever runs the panel. These pages are in the repository, and have no guide on the website. */
export const repoDocs = {
    'app-key': `${REPOSITORY}/backups.md#give-the-app-its-key`,
    connections: `${REPOSITORY}/connections.md`,
    encoding: `${REPOSITORY}/backups.md#another-encoding`,
    extension: `${REPOSITORY}/backups.md#an-extension-that-only-a-superuser-may-add`,
    data: `${REPOSITORY}/data.md`,
    mail: `${REPOSITORY}/mail.md`,
    cloudflare: `${REPOSITORY}/domains.md#a-site-behind-cloudflare-or-another-proxy`,
} as const;
