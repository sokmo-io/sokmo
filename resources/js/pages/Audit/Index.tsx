import { Link, router, usePage, useRemember } from '@inertiajs/react';
import { planWords } from '@/components/BackupPlan';
import { ChevronRight, Search } from '@/components/icons';
import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Bars, type BarDatum } from '@/components/charts';
import { DiaryChip, noBreakIdents } from '@/components/DiaryList';
import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { control } from '@/components/Field';
import { FirstRunEmpty, useFirstRun } from '@/components/FirstRun';
import { Ident } from '@/components/Ident';
import { NewPill } from '@/components/NewPill';
import { PageHeader } from '@/components/PageHeader';
import { FilterSheet, PhoneRow } from '@/components/Phone';
import { Segmented } from '@/components/Segmented';
import { Time } from '@/components/Time';
import { Unknown } from '@/components/Unknown';
import { useHotkey, useListNav } from '@/hooks/useHotkeys';
import { useLeaving } from '@/hooks/useLeaving';
import { useListMotion } from '@/hooks/useListMotion';
import { useLiveHold } from '@/hooks/useLiveHold';
import { useLivePoll } from '@/hooks/useLivePoll';
import { useQueryParam } from '@/hooks/useQueryParam';
import { useStuck } from '@/hooks/useStuck';
import { useRoomy } from '@/hooks/useWide';
import { announce } from '@/lib/announce';
import { cn } from '@/lib/cn';
import { calendarDay, dayHeading, dayKey, formatList, formatNumber, plural, pluralWord } from '@/lib/format';
import { ariaKeys } from '@/lib/hotkeys';
import { mergePages, type Pages } from '@/lib/liveFeed';
import { aRole } from '@/lib/roles';
import { type Tone } from '@/lib/status';
import type { AuditEntry } from '@/types/models';
import type { AuditIndexPageProps } from '@/types/pages';
import type { TeamRole } from '@/types/shared';

/*
 * The diary in the Overview's voice: "Codex tried to restart shop-worker.
 * Denied." An activity-per-day strip on top, then a glyph tile, the sentence, a mono line of ids, the
 * time on the right. Grouped by day under sticky mono labels, filtered by
 * who acted and how it ended (kept in the URL), each row linked to what it
 * touched. A denied or failed row opens to show what the call held and needed.
 */

type ActorFilter = 'all' | 'user' | 'agent' | 'github' | 'sokmo';
type ResultFilter = 'all' | 'failed' | 'denied';

const actorFilters: Array<{ value: ActorFilter; label: string }> = [
    { value: 'all', label: 'Everyone' },
    { value: 'user', label: 'People' },
    { value: 'agent', label: 'AI clients' },
    { value: 'github', label: 'GitHub' },
    { value: 'sokmo', label: 'Sokmo' },
];

const resultFilters: Array<{ value: ResultFilter; label: string }> = [
    { value: 'all', label: 'Any result' },
    { value: 'failed', label: 'Failed' },
    { value: 'denied', label: 'Denied' },
];

function resultKind(result: string): 'ok' | 'failed' | 'denied' | 'other' {
    const value = result.toLowerCase();
    if (['ok', 'success', 'succeeded', 'allowed', 'done'].includes(value)) {
        return 'ok';
    }
    if (['denied', 'rejected', 'forbidden', 'unauthorized'].includes(value)) {
        return 'denied';
    }
    if (['failed', 'error'].includes(value)) {
        return 'failed';
    }
    return 'other';
}

function resultTone(result: string): Tone {
    const kind = resultKind(result);
    if (kind === 'ok') {
        return 'ok';
    }
    if (kind === 'failed' || kind === 'denied') {
        return 'bad';
    }
    const value = result.toLowerCase();
    if (value === 'rolled_back' || value === 'rolled back') {
        return 'done';
    }
    return 'neutral';
}

/** A verb in two forms: what was done, and what was tried ("deployed X" / "deploy X"). */
interface Verb {
    done: (target: string) => string;
    tried: (target: string) => string;
}

const verb = (past: string, base: string, after = ''): Verb => ({
    done: (target) => `${past}${target ? ` ${target}` : ''}${after}`,
    tried: (target) => `${base}${target ? ` ${target}` : ''}${after}`,
});

/** Actions by their audit name and their MCP tool name. */
const verbs: Record<string, Verb> = {
    'site.deploy': verb('deployed', 'deploy'),
    deploy_site: verb('deployed', 'deploy'),
    'site.rollback': {
        done: (t) => `rolled ${t || 'a site'} back`,
        tried: (t) => `roll ${t || 'a site'} back`,
    },
    rollback: {
        done: (t) => `rolled ${t || 'a site'} back`,
        tried: (t) => `roll ${t || 'a site'} back`,
    },
    rollback_site: {
        done: (t) => `rolled ${t || 'a site'} back`,
        tried: (t) => `roll ${t || 'a site'} back`,
    },
    'site.queue.retry': verb('retried failed jobs on', 'retry failed jobs on'),
    'site.queue.forget': verb('deleted a failed job on', 'delete a failed job on'),
    'site.queue.flush': verb('deleted all failed jobs on', 'delete all failed jobs on'),
    queue_status: verb('checked the queue on', 'check the queue on'),
    retry_failed_job: verb('retried a failed job on', 'retry a failed job on'),
    'daemon.restart': verb('restarted', 'restart'),
    restart_daemon: verb('restarted', 'restart'),
    'site.create': verb('created the site', 'create the site'),
    'site.rename': verb('renamed the site', 'rename the site'),
    'site.update': verb('changed the settings of', 'change the settings of'),
    'site.delete': verb('removed the site', 'remove the site'),
    'server.risk_accept': verb('accepted a risk on', 'accept a risk on'),
    'server.risk_change': verb('changed an accepted risk on', 'change an accepted risk on'),
    'server.risk_end': verb('stopped accepting a risk on', 'stop accepting a risk on'),
    'server.tuning': verb('changed how sites reach PostgreSQL on', 'change how sites reach PostgreSQL on'),
    server_tuning: verb('checked the tuning of', 'check the tuning of'),
    apply_server_tuning: verb('changed the tuning of', 'change the tuning of'),
    'site.database_way': verb('changed the way to the database of', 'change the way to the database of'),
    'server.update': verb('changed the settings of', 'change the settings of'),
    'server.reboot_window': verb('changed the reboot window of', 'change the reboot window of'),
    'panel.update': verb('updated Sokmo to', 'update Sokmo to'),
    'panel.restored': verb('went back to', 'go back to'),
    'panel.checks.on': { done: () => 'turned on the check for new versions', tried: () => 'turn on the check' },
    'panel.checks.off': {
        done: () => 'turned off the check for new versions',
        tried: () => 'turn off the check',
    },
    'agent.configure': verb('configured the agent on', 'configure the agent on'),
    'notification_channel.create': verb('added the notification channel', 'add the notification channel'),
    'notification_channel.update': verb('changed the notification channel', 'change the notification channel'),
    'notification_channel.delete': verb('removed the notification channel', 'remove the notification channel'),
    'notification_channel.test': verb('asked for a test message to', 'ask for a test message to'),
    'outage.react': verb('said “I am on it” for', 'say “I am on it” for'),
    'outage.withdraw': verb('is no longer on the outage of', 'take back “I am on it” for'),
    'panel.heartbeat.set': verb('set up the ping to', 'set up the ping to'),
    'panel.heartbeat.remove': verb('turned off the ping to', 'turn off the ping to'),
    'server.droplet.create': verb('created the droplet', 'create the droplet'),
    'server.pair.connect': verb('connected an app server to', 'connect an app server to'),
    'digitalocean.connect': verb('connected', 'connect'),
    'digitalocean.replace': verb('replaced the token of', 'replace the token of'),
    'digitalocean.remove': verb('removed the token of', 'remove the token of'),
    'status_page.create': verb('created the status page', 'create the status page'),
    'status_page.update': verb('changed the status page', 'change the status page'),
    'status_page.publish': verb('published the status page', 'publish the status page'),
    'status_page.unpublish': verb('unpublished the status page', 'unpublish the status page'),
    'status_page.delete': verb('deleted the status page', 'delete the status page'),
    'incident.open': verb('opened an incident on', 'open an incident on'),
    'incident.note': verb('added a note to an incident on', 'add a note to an incident on'),
    'incident.note.edit': verb('changed a note on an incident on', 'change a note on an incident on'),
    'incident.edit': verb('renamed an incident on', 'rename an incident on'),
    'incident.close': verb('resolved an incident on', 'resolve an incident on'),
    'incident.delete': verb('deleted an incident on', 'delete an incident on'),
    'storage.create': verb('added the storage connection', 'add the storage connection'),
    'storage.update': verb('changed the storage connection', 'change the storage connection'),
    'storage.delete': verb('removed the storage connection', 'remove the storage connection'),
    'storage.test': verb('tested the storage connection', 'use the storage connection'),
    'storage.attach': verb('attached the storage connection', 'attach the storage connection'),
    'backup.start': verb('asked for a backup of', 'ask for a backup of'),
    'backup.finish': verb('backed up', 'back up'),
    'backup.download': verb('downloaded a backup of', 'download a backup of'),
    'backup.delete': verb('deleted a backup of', 'delete a backup of'),
    'backup.expire': verb('deleted', 'delete'),
    'backup.check': verb('opened', 'open'),
    'backup.plan': verb('changed the backup schedule of', 'change the backup schedule of'),
    'restore.start': verb('asked to restore a backup of', 'ask to restore a backup of'),
    'restore.finish': verb('restored a backup of', 'restore a backup of'),
    'restore.stop': verb('stopped the restore of a backup of', 'stop the restore of a backup of'),
    'restore.switch': verb('asked to switch to the restored database of', 'switch to the restored database of'),
    'restore.switched': verb('switched to the restored database of', 'switch to the restored database of'),
    'restore.back': verb('asked to go back to the database from before on', 'go back to the database from before on'),
    'restore.returned': verb('went back to the database from before on', 'go back to the database from before on'),
    'restore.remove': verb('asked to remove the second database of', 'remove the second database of'),
    'restore.removed': verb('removed the second database of', 'remove the second database of'),
    'restore.test': verb('asked for a restore test of', 'ask for a restore test of'),
    'restore.tested': verb('tested the newest backup of', 'test the newest backup of'),
    'panel_copy.plan': {
        done: () => 'set up the nightly copy of Sokmo',
        tried: () => 'set up the nightly copy of Sokmo',
    },
    'panel_copy.start': { done: () => 'asked for a copy of Sokmo', tried: () => 'ask for a copy of Sokmo' },
    'panel_copy.finish': { done: () => 'copied Sokmo', tried: () => 'copy Sokmo' },
    'recovery_file.download': {
        done: () => 'downloaded the recovery file of Sokmo',
        tried: () => 'download the recovery file of Sokmo',
    },
    'backup_key.download': { done: () => 'downloaded the backup key', tried: () => 'download the backup key' },
    'project.created': verb('created the project', 'create the project'),
    'project.renamed': verb('renamed the project', 'rename the project'),
    'project.deleted': verb('deleted the project', 'delete the project'),
    'server.moved': verb('moved the server', 'move the server'),
    'site.moved': verb('moved the site', 'move the site'),
    'team.create': verb('created the team', 'create the team'),
    'team.invite.cancel': verb('cancelled an invitation', 'cancel an invitation'),
    'team.remove': verb('removed', 'remove', ' from the team'),
    'team.leave': verb('left the team', 'leave the team'),
    'profile.update': verb('changed their name', 'change their name'),
    'password.update': verb('changed their password', 'change their password'),
    'site.setup': verb('set up', 'set up'),
    'site.php': verb('changed the PHP version of', 'change the PHP version of'),
    'site.php_extensions': verb('changed the PHP extensions of', 'change the PHP extensions of'),
    'site.php_settings': verb('changed the PHP settings of', 'change the PHP settings of'),
    'site.redis.add': verb('added Redis to', 'add Redis to'),
    'site.redis.limit': verb('changed the memory limit of Redis for', 'change the memory limit of Redis for'),
    'site.redis.move': verb('changed what is in Redis for', 'change what is in Redis for'),
    'site.redis.remove': verb('removed Redis from', 'remove Redis from'),
    'server.database_install': verb('installed a database on', 'install a database on'),
    'server.php_remove': verb('removed a PHP version from', 'remove a PHP version from'),
    'server.create': verb('added the server', 'add the server'),
    'server.root_key.add': verb('added an SSH key to root on', 'add an SSH key to root on'),
    'server.root_key.claim': verb('picked their own SSH key on root of', 'pick their own SSH key on root of'),
    'server.provision': verb('provisioned', 'provision'),
    'server.connect.expire': verb('removed the unused draft', 'remove the unused draft'),
    'database.revoke': verb('closed the database access of', 'close the database access of'),
    'server.delete': verb('removed the server', 'remove the server'),
    'server.host_key.pin': verb('verified the host key of', 'verify the host key of'),
    'server.host_key.reset': verb('removed the host key of', 'remove the host key of'),
    'server.host_key': verb('re-trusted the host key of', 're-trust the host key of'),
    'environment.update': verb('changed the environment of', 'change the environment of'),
    'server.visitors': verb(
        'changed what visitors without a site get on',
        'change what visitors without a site get on',
    ),
    set_visitors: verb('changed what visitors without a site get on', 'change what visitors without a site get on'),
    set_env: verb('changed the environment of', 'change the environment of'),
    list_env: verb('listed the environment keys on', 'list the environment keys on'),
    'env.update': verb('changed the environment of', 'change the environment of'),
    'env.set': verb('changed the environment of', 'change the environment of'),
    'env.delete': verb('removed a key from', 'remove a key from'),
    'oauth.revoke': verb('disconnected', 'disconnect'),
    'token.create': verb('made the access token', 'make the access token'),
    'token.revoke': verb('revoked the access token', 'revoke the access token'),
    list_members: verb('listed the team members', 'list the team members'),
    list_sites: verb('listed the sites', 'list the sites'),
    list_servers: verb('listed the servers', 'list the servers'),
    'team.switch': verb('switched to the team', 'switch to the team'),
    'account.rescue_link': verb(
        'made a link to open the account of',
        'make a link to open the account of',
        ' again, from the panel’s server',
    ),
    'account.rescue': verb(
        'set a new password with a link from the panel’s server',
        'set a new password with a link from the panel’s server',
    ),
    'passkey.add': verb('added the passkey', 'add the passkey'),
    'passkey.remove': verb('removed the passkey', 'remove the passkey'),
    login: verb('signed in', 'sign in'),
    'device.remember': verb('chose to stay signed in on', 'stay signed in on'),
    'device.forget': verb('signed out', 'sign out'),
    'sessions.revoke': verb('signed out everywhere', 'sign out everywhere'),
    deploy: verb('deployed', 'deploy'),
    'environment.push': verb('pushed the environment to', 'push the environment to'),
    get_env: verb('revealed a Config value on', 'reveal a Config value on'),
    'environment.reveal': verb('revealed a Config value on', 'reveal a Config value on'),
    'site.app_key': verb('saved the app key of', 'save the app key of'),
    'site.app_key.download': verb('downloaded the app key of', 'download the app key of'),
    'site.app_key.keep': verb('kept the app key on the server of', 'keep the app key on the server of'),
    'site.database_login': verb('looked at the database password of', 'look at the database password of'),
    'site.database_login.add': verb('made a database login on', 'make a database login on'),
    'site.database_login.remove': verb('removed a database login from', 'remove a database login from'),
    'site.database_password': verb('gave a new password to the database of', 'give a new password to the database of'),
    'environment.show': verb('made settings readable on', 'make settings readable on'),
    'server.connect.create': verb('made an install command for', 'make an install command for'),
    create_connect_command: verb('made an install command for', 'make an install command for'),
    'server.found.agree': verb('agreed to the setup of', 'agree to the setup of'),
    'server.connect.confirm': verb('confirmed the address of', 'confirm the address of'),
    'server.connect.use': verb('connected the server', 'connect the server'),
    'server.agent': verb('installed the agent on', 'install the agent on'),
    'agent.update': verb('updated the agent on', 'update the agent on'),
    'server.database_restart': verb('restarted a database program on', 'restart a database program on'),
    'server.database_start': verb('started a database program on', 'start a database program on'),
    'server.postgres_restart': verb('restarted PostgreSQL on', 'restart PostgreSQL on'),
    'ssh_key.create': verb('added the SSH key', 'add the SSH key'),
    'ssh_key.delete': verb('removed the SSH key', 'remove the SSH key'),
    'ssh_access.grant': verb('granted SSH access to', 'grant SSH access to'),
    'ssh_access.revoke': verb('asked to revoke SSH access to', 'revoke SSH access to'),
    'github.register': verb('registered the GitHub App', 'register the GitHub App'),
    'github.install': verb('installed the GitHub App', 'install the GitHub App'),
    // The target is the account's email; the sentence already says whose account it is.
    'two_factor.enable': verb('turned on two-factor sign-in', 'turn on two-factor sign-in'),
    'two_factor.disable': verb('turned off two-factor sign-in', 'turn off two-factor sign-in'),
    create_site: verb('created the site', 'create the site'),
    site_status: verb('checked the status of', 'check the status of'),
    deploy_log: verb('read the deploy log of', 'read the deploy log of'),
    app_log: verb('read the app log of', 'read the app log of'),
    list_repositories: verb('listed the GitHub repositories', 'list the GitHub repositories'),
    list_branches: verb('listed the branches of', 'list the branches of'),
    inspect_repository: verb('looked into a repository', 'look into a repository'),
    dns_status: verb('checked the DNS of', 'check the DNS of'),
};

/** Actions whose target would only repeat the person or the sentence. */
const untargeted = new Set([
    'two_factor.enable',
    'two_factor.disable',
    'login',
    'sessions.revoke',
    'profile.update',
    'password.update',
    'account.rescue',
]);

/** An agent can name a site this workspace doesn't have; the panel then keeps its raw id ("site:4"). */
function readableTarget(target: string | null | undefined): string {
    const unknown = target?.match(/^(site|server):(\d+)$/);
    return unknown ? `an unknown ${unknown[1]} (#${unknown[2]})` : (target ?? '');
}

function sentence(entry: AuditEntry): string {
    if (entry.meta?.words) return entry.meta.words;
    if (entry.action === 'login' && entry.meta?.method === 'passkey') return 'signed in with a passkey.';
    if (entry.action === 'account.rescue' && entry.meta?.second_factor) {
        return 'set a new password with a link from the panel’s server. Their passkeys and authenticator app were removed.';
    }
    if (entry.action === 'oauth.grant') {
        return `allowed ${entry.target} with ${entry.meta?.grant_scope} access via ${entry.meta?.redirect_host}.`;
    }
    if (entry.action === 'oauth.refresh_reuse') {
        return `blocked a reused refresh token for ${entry.target} and disconnected the app.`;
    }
    if (entry.action === 'device.reuse') {
        return `signed out ${entry.target}, because an old copy of its sign-in was used.`;
    }
    const invited = entry.meta?.email ?? 'someone';
    const asRole = entry.meta?.role ? ` as ${aRole(entry.meta.role as TeamRole)}` : '';
    if (entry.action === 'team.invite') return `invited ${invited}${asRole}.`;
    if (entry.action === 'team.invite.cancel' && entry.meta?.email) return `cancelled the invitation of ${invited}.`;
    if (entry.action === 'team.join') return `joined the team${asRole}.`;
    if (entry.action === 'team.role') {
        return `changed the role of ${entry.target} from ${entry.meta?.previous_role} to ${entry.meta?.role}.`;
    }
    const known = verbs[entry.action];
    const target = untargeted.has(entry.action) ? '' : readableTarget(entry.target);
    const over = entry.actor_type === 'agent' ? ' over MCP' : '';
    const kind = resultKind(entry.result);
    if (entry.action === 'project.renamed' && entry.meta?.previous_name) {
        return `renamed the project ${entry.meta.previous_name} to ${target}.`;
    }
    if (entry.action === 'server.packages' || entry.action === 'server.restarted') {
        const { installed, answered } = entry.meta ?? {};
        const what =
            entry.action === 'server.packages'
                ? `saw an update on ${target}: ${installed}.`
                : `saw that ${target} was started again.`;
        return answered ? `${what} ${answered}.` : what;
    }
    if (entry.action === 'server.address') {
        const { from, to } = entry.meta ?? {};
        return to
            ? `saw the second address of ${target} change from ${from} to ${to}.`
            : `saw that ${target} no longer has the address ${from}.`;
    }
    if (entry.action === 'site.php_extensions') {
        const { from, to, again, longer, ended } = entry.meta ?? {};
        if (ended) return `turned off ${ended} on ${target}, because the time was over.`;
        if (again) {
            if (entry.result === 'started') return `asked to try ${again} again on ${target}.`;
            return kind === 'failed'
                ? `couldn’t bring ${again} back on ${target}.`
                : `brought ${again} back on ${target}.`;
        }
        if (longer) {
            if (entry.result === 'started') return `asked to keep ${longer} on ${target}.`;
            return kind === 'failed' ? `couldn’t keep ${longer} on ${target}.` : `keeps ${longer} on ${target}.`;
        }
        const was = from && to ? `: ${to}, before ${from}` : '';
        if (entry.result === 'started') return `asked for other PHP extensions for ${target}${was}.`;
        return kind === 'failed'
            ? `couldn’t change the PHP extensions of ${target}.`
            : `changed the PHP extensions of ${target}${was}.`;
    }
    if (entry.meta?.from && entry.meta.to) {
        const { from, to } = entry.meta;
        if (entry.action === 'site.branch') return `changed the branch of ${target} from ${from} to ${to}.`;
        if (entry.action === 'site.health_path') return `changed the health path of ${target} from ${from} to ${to}.`;
        if (entry.action === 'site.php') {
            if (entry.result === 'started') return `started moving ${target} from PHP ${from} to ${to}.`;
            return kind === 'failed'
                ? `couldn’t move ${target} from PHP ${from} to ${to}.`
                : `moved ${target} from PHP ${from} to ${to}.`;
        }
    }
    if (entry.action === 'site.main_domain' && entry.meta?.from && entry.meta.to) {
        const { from, to } = entry.meta;
        if (entry.result === 'queued') return `asked to make ${to} the main domain instead of ${from}.`;
        return kind === 'failed'
            ? `couldn’t make ${to} the main domain instead of ${from}.`
            : `changed the main domain from ${from} to ${to}.`;
    }
    if (entry.action === 'site.php_settings' && entry.result === 'started') {
        return `asked for other PHP settings for ${target}.`;
    }
    if (entry.action === 'server.database_install' && entry.meta?.program) {
        const what = `${entry.meta.program} ${entry.meta.version} on ${target}`;
        if (entry.result === 'started') return `asked for ${what}.`;
        return kind === 'failed' ? `couldn’t install ${what}.` : `installed ${what}.`;
    }
    if (entry.action === 'server.php_remove' && entry.meta?.version) {
        const what = `PHP ${entry.meta.version} from ${target}`;
        if (entry.result === 'started') return `asked to remove ${what}.`;
        return kind === 'failed' ? `couldn’t remove ${what}.` : `removed ${what}.`;
    }
    if (entry.action.startsWith('site.domain.') && entry.meta?.domain) {
        const { domain } = entry.meta;
        if (entry.action === 'site.domain.add') return `added the domain ${domain} to ${target}.`;
        if (entry.action === 'site.domain.remove') return `removed the domain ${domain} from ${target}.`;
        return `changed what the domain ${domain} of ${target} does.`;
    }
    if (entry.action === 'panel.update' && entry.result === 'cancelled') {
        return `cancelled the update of Sokmo to ${target}.`;
    }
    if (/^(server|site)\.moved$/.test(entry.action) && entry.meta?.project) {
        const { names, project, sites } = entry.meta;
        // Several are named by their number, such as "4 servers"; `names` lists them in the details.
        const what = names ? target : `the ${entry.action.split('.')[0]} ${target}`;
        return `moved ${what}${sites ? ` and ${plural(sites, 'site')}` : ''} to ${project}.`;
    }
    if (entry.action === 'deploy' && entry.result === 'waiting') {
        return `is waiting to deploy to ${target}.`;
    }
    if (entry.action === 'server.connect.use' && entry.result === 'pending') {
        return `reported a different source address for ${target}.`;
    }
    if (entry.action === 'env.update') {
        const keys = entry.meta?.key || 'the environment';
        if (entry.result === 'queued') {
            return entry.meta?.restart
                ? `queued a change to ${keys} and a restart of ${target}.`
                : `queued a change to ${keys} on ${target}.`;
        }
        if (kind === 'failed') {
            return entry.meta?.restarted
                ? `restarted ${target} with ${keys}, but the health check failed.`
                : `couldn’t apply ${keys} on ${target}.`;
        }
        return entry.meta?.restarted
            ? `applied ${keys} on ${target} and verified its health after restart.`
            : `saved ${keys} on ${target} without restarting.`;
    }
    if (entry.action === 'site.delete' && entry.result === 'started') {
        return `started removing the site ${target}.`;
    }
    if (entry.action === 'backup.delete' && entry.result === 'started') {
        return `asked to delete a backup of ${target}.`;
    }
    if (entry.action === 'server.delete' && entry.meta?.panel_only) {
        const sites = entry.meta.sites === 1 ? 'its site' : plural(entry.meta.sites ?? 0, 'site');
        return `removed the server ${target} and ${sites} from the panel only.`;
    }
    if (entry.action === 'database.revoke' && entry.meta?.server) {
        return kind === 'failed'
            ? `couldn’t close the database access of ${target} on ${entry.meta.server}. Its database user may still be there.`
            : `closed the database access of ${target} on ${entry.meta.server}.`;
    }
    if (entry.action === 'site.delete' && entry.result === 'succeeded') {
        if (entry.meta?.panel_only) return `removed the site ${target} from the panel only.`;
        if (entry.meta?.number_taken)
            return `removed the site ${target} from the panel. It was not on its server, so nothing was removed there.${entry.meta.database === 'left' ? ' Its database on another server was not deleted.' : ''}`;
        if (entry.meta?.database === 'left')
            return `removed the site ${target}. Its database stays on a server that did not answer.`;
        if (entry.meta?.database === 'dropped' && entry.meta.names)
            return `removed the site ${target} and deleted its databases ${formatList(entry.meta.names)}.`;
        if (entry.meta?.database === 'dropped') return `removed the site ${target} and deleted its database and role.`;
        if (entry.meta?.database === 'kept')
            return `removed the site ${target} and kept its database with access revoked.`;
    }
    if (entry.action === 'ssh_key.delete' && entry.meta?.key) {
        // The servers hear of it after this entry.
        return kind === 'failed'
            ? `couldn’t remove the SSH key ${entry.meta.key} from ${target}.`
            : `asked to take the SSH key ${entry.meta.key} off ${target}.`;
    }
    if (entry.action === 'ssh_key.claim') {
        return `saved the SSH key ${entry.meta?.key ?? ''} found on ${target}.`;
    }
    if ((entry.action === 'environment.reveal' || entry.action === 'get_env') && entry.result === 'succeeded') {
        return `revealed ${entry.meta?.key ?? 'a Config value'} on ${target}${over}.`;
    }
    if (entry.action === 'site.database_login' && entry.meta?.how === 'copied') {
        return `copied the database login of ${target}.`;
    }
    if (entry.action.startsWith('site.database_login.') && entry.meta?.login) {
        const { login, access } = entry.meta;
        if (entry.action === 'site.database_login.add') {
            return kind === 'failed'
                ? `couldn’t make a database login for ${login} on ${target}.`
                : `made a login for ${login} to ${access === 'write' ? 'read and change' : 'read'} the database of ${target}.`;
        }
        return kind === 'failed'
            ? `couldn’t remove the database login of ${login} from ${target}.`
            : `removed the database login of ${login} from ${target}.`;
    }
    if (entry.action === 'site.database_password') {
        if (entry.result === 'started') return `asked for a new database password for ${target}.`;
        return kind === 'failed'
            ? `couldn’t give the database of ${target} a new password.`
            : `gave the database of ${target} a new password.`;
    }
    if (entry.action === 'server.tuning') {
        const back = entry.meta?.direction === 'back';
        if (entry.result === 'started')
            return back
                ? `asked for the old way to PostgreSQL on ${target}.`
                : `asked to let the sites of ${target} reach PostgreSQL directly.`;
        if (kind === 'failed')
            return back
                ? `stopped before all sites of ${target} had the old way to PostgreSQL.`
                : `stopped before all sites of ${target} reached PostgreSQL directly.`;
        return back
            ? `brought the old way to PostgreSQL back on ${target}.`
            : `let the sites of ${target} reach PostgreSQL directly.`;
    }
    if (entry.action === 'environment.show') {
        return `made ${entry.meta?.key ?? 'a setting'} readable on ${target}.`;
    }
    if (entry.action === 'storage.attach' && entry.meta?.site) {
        return `attached the storage connection ${target} to ${entry.meta.site}.`;
    }
    if (entry.action === 'backup.finish' && entry.result === 'stopped') {
        return `stopped the backup of ${target}.`;
    }
    if (entry.action === 'restore.finish') {
        if (entry.result === 'succeeded') return `restored a backup of ${target} into a new database.`;
        if (entry.result === 'stopped') return `stopped the restore of ${target}.`;
    }
    if (entry.action === 'restore.tested') {
        if (entry.result === 'succeeded') return `tested the newest backup of ${target}, and it restores.`;
        if (entry.result === 'failed') return `tested the newest backup of ${target}, and it does not restore.`;
        return `did not finish the restore test of ${target}.`;
    }
    if (entry.action === 'backup.plan' && entry.meta?.every) {
        return entry.meta.every === 'off'
            ? `turned off the backups of ${target}${over}.`
            : `set the backups of ${target} to ${planWords(entry.meta.every, entry.meta.keep_days ?? null).toLowerCase()}${over}.`;
    }
    if (!known) {
        const what = `ran ${entry.action}${target ? ` on ${target}` : ''}`;
        return kind === 'denied'
            ? `tried to run ${entry.action}${target ? ` on ${target}` : ''}${over}.`
            : kind === 'failed'
              ? `tried to run ${entry.action}${target ? ` on ${target}` : ''}${over}.`
              : `${what}${over}.`;
    }
    if (kind === 'denied') {
        return `tried to ${known.tried(target)}${over}.`;
    }
    if (kind === 'failed') {
        return `tried to ${known.tried(target)}${over}.`;
    }
    const done = known.done(target);
    // The entry says what somebody asked for. Another one says how it ended.
    if (['queued', 'started'].includes(entry.result) && !done.startsWith('asked ')) {
        return `asked to ${known.tried(target)}${over}.`;
    }
    return `${done}${over}.`;
}

const targetPaths: Record<string, string> = {
    site: '/sites/',
    server: '/servers/',
    deployment: '/deployments/',
    status_page: '/status-pages/',
};

/** Where a row leads: the backend's URL, else its target type and id. */
function linkFor(entry: AuditEntry): string | null {
    if (entry.target_url) {
        return entry.target_url;
    }
    if (entry.target_type && entry.target_id !== null && entry.target_id !== undefined) {
        if (entry.target_type === 'token') {
            return '/agents';
        }
        const base = targetPaths[entry.target_type];
        if (base) {
            return `${base}${entry.target_id}`;
        }
    }
    return null;
}

const actorWord: Record<string, string> = {
    user: 'Person',
    agent: 'AI client',
    github: 'GitHub',
    sokmo: 'Automatic',
};

/**
 * The quiet line under a sentence, in words: who kind, the token when it isn't the name already shown,
 * and where the call came from. The action's internal name stays in the details and in search.
 */
function metaLine(entry: AuditEntry): string {
    const meta = entry.meta ?? {};
    const token = meta.token_name && meta.token_name !== entry.actor_name ? `token ${meta.token_name}` : null;
    return [actorWord[entry.actor_type] ?? entry.actor_type, token, meta.ip ? `from ${meta.ip}` : null]
        .filter((part): part is string => Boolean(part))
        .join(' · ');
}

/** What the button in the sheet of an entry says. */
const openWord: Record<string, string> = {
    site: 'Open the site',
    server: 'Open the server',
    deployment: 'Open the deploy',
    status_page: 'Open the status page',
    token: 'Open AI clients',
};

const about =
    'Everything that happened here: people, AI clients over MCP, GitHub pushes and Sokmo itself. Newest first.';

const DAYS = 14;

/** Entries per day for the last 14 days, ending today, failed or denied in red. */
function activityDays(days: AuditIndexPageProps['activity']) {
    const data: BarDatum[] = days.map(({ date, total, bad }) => ({
        id: date,
        label: calendarDay(date),
        detail: dayHeading(`${date}T12:00:00`),
        parts: [
            { value: total - bad, tone: 'neutral', name: 'done' },
            { value: bad, tone: 'bad', name: 'failed or denied' },
        ],
    }));
    return {
        data,
        total: days.reduce((sum, day) => sum + day.total, 0),
        bad: days.reduce((sum, day) => sum + day.bad, 0),
    };
}

/**
 * Everything read so far under one address: polls bring the first page again and again, and "Load older" adds
 * to the end. Remembered with the page, so that going back finds the older entries too.
 */
function useDiary(url: string, page: Pages<AuditEntry>): Pages<AuditEntry> {
    const [kept, keep] = useRemember({ url, ...page }, 'diary');
    const diary = useMemo(
        () => (kept.url === url ? mergePages(kept, page) : page),
        // `kept` is what this made the last time.
        [url, page.entries, page.next],
    );
    useEffect(() => keep({ url, ...diary }), [url, diary]);
    return diary;
}

/** Says once what a poll brought: the entry itself, or how many. */
function useSpokenArrivals(view: string, entries: AuditEntry[]) {
    const last = useRef({ view, newest: entries[0]?.id });
    useEffect(() => {
        const before = last.current;
        last.current = { view, newest: entries[0]?.id };
        if (before.view !== view || before.newest === undefined || before.newest === entries[0]?.id) return;
        const at = entries.findIndex((entry) => entry.id === before.newest);
        if (at === 1) announce(`${entries[0].actor_name} ${sentence(entries[0])}`);
        else announce(at === -1 ? 'Many new entries.' : `${formatNumber(at)} new entries.`);
    }, [view, entries]);
}

export default function AuditIndex({ entries: page, next_page, activity: counts }: AuditIndexPageProps) {
    const { url } = usePage();
    const { entries: known, next } = useDiary(url, { entries: page, next: next_page });
    useSpokenArrivals(url, known);
    const run = useFirstRun();
    const roomy = useRoomy();
    // One sheet for every row of a phone: the list can be hundreds long.
    const [shownEntry, showEntry] = useState<AuditEntry | null>(null);
    const [actor, setActor] = useState(useQueryParam('actor') ?? 'all');
    const [result, setResult] = useState(useQueryParam('result') ?? 'all');
    const [query, setQuery] = useState(useQueryParam('q') ?? '');
    const [loading, setLoading] = useState(false);
    const timer = useRef<number | undefined>(undefined);
    const request = useRef(0);
    useEffect(() => () => window.clearTimeout(timer.current), []);

    function filter(who: string, outcome: string, text: string, delay = 0) {
        setActor(who);
        setResult(outcome);
        setQuery(text);
        const visit = ++request.current;
        setLoading(true);
        window.clearTimeout(timer.current);
        timer.current = window.setTimeout(() => {
            router.get(
                '/audit',
                {
                    ...(who !== 'all' && { actor: who }),
                    ...(outcome !== 'all' && { result: outcome }),
                    ...(text && { q: text }),
                },
                {
                    only: ['entries', 'next_page'],
                    reset: ['entries'],
                    preserveState: true,
                    preserveScroll: true,
                    replace: true,
                    onFinish: () => {
                        if (visit === request.current) setLoading(false);
                    },
                },
            );
        }, delay);
    }

    function loadOlder() {
        if (!next || loading) return;
        const visit = ++request.current;
        router.get(
            next,
            {},
            {
                only: ['entries', 'next_page'],
                preserveScroll: true,
                preserveState: true,
                preserveUrl: true,
                onStart: () => setLoading(true),
                onFinish: () => {
                    if (visit === request.current) setLoading(false);
                },
            },
        );
    }

    const [open, setOpen] = useState<Set<number>>(new Set());
    const searchRef = useRef<HTMLInputElement>(null);

    useHotkey('/', () => searchRef.current?.focus(), {
        description: 'Search the diary',
        group: 'This page',
    });

    const activity = useMemo(() => activityDays(counts), [counts]);
    const leaving = useLeaving();
    useLivePoll(!loading && !leaving, 15_000, ['entries', 'next_page', 'activity'], 'pause', ['entries']);

    // The live end is the top of the list. Someone who scrolled past it, or picked a row with J and K, is reading.
    const list = useRef<HTMLDivElement | null>(null);
    const picked = useRef(-1);
    function atTop() {
        const box = list.current;
        if (!box) return true;
        const under = Number.parseFloat(getComputedStyle(box).scrollMarginTop) || 0;
        return picked.current < 0 && box.getBoundingClientRect().top >= under;
    }
    const { held, check, release } = useLiveHold(known[0]?.id, true, atTop, url);
    useEffect(() => {
        window.addEventListener('scroll', check, { passive: true });
        return () => window.removeEventListener('scroll', check);
    }, [check]);
    const from = held === null ? 0 : known.findIndex((entry) => entry.id === held);
    // So much is new that the held entry is on a later page: what is on the screen stays until the reader is back.
    const last = useRef(known);
    const lost = from === -1 && known.length > 0;
    const entries = useMemo(() => (lost ? last.current : known.slice(Math.max(from, 0))), [known, from, lost]);
    useLayoutEffect(() => {
        last.current = entries;
    }, [entries]);
    const waiting = lost ? known.length : Math.max(from, 0);

    const links = entries.map((entry) => linkFor(entry));
    const nav = useListNav(links);
    picked.current = nav.active;
    useEffect(check, [nav.active, check]);

    const days: Array<{
        key: string;
        label: string;
        rows: Array<{ entry: AuditEntry; index: number }>;
    }> = [];
    entries.forEach((entry, index) => {
        const key = dayKey(entry.created_at);
        const last = days[days.length - 1];
        if (last && last.key === key) {
            last.rows.push({ entry, index });
        } else {
            days.push({
                key,
                label: dayHeading(entry.created_at),
                rows: [{ entry, index }],
            });
        }
    });

    // More rows at the end are older ones that someone asked for.
    // Entries that arrive by themselves are spoken as they come; this counts what a filter or "Load older" shows.
    const view = `${url} ${entries.at(-1)?.id}`;
    const shown = useRef({ view, count: entries.length });
    if (shown.current.view !== view) shown.current = { view, count: entries.length };
    const counted = shown.current.count;

    const listMotion = useListMotion<HTMLDivElement>(
        [...days.flatMap((day) => [day.key, ...day.rows.map(({ entry }) => entry.id)]), 'more'],
        view,
    );
    const listRef = useCallback(
        (element: HTMLDivElement | null) => {
            list.current = element;
            listMotion(element);
        },
        [listMotion],
    );

    function showNew() {
        // Scroll first: the list then moves from where the reader sees it.
        list.current?.scrollIntoView({ block: 'start', behavior: 'instant' });
        list.current?.focus({ preventScroll: true });
        nav.setActive(-1);
        picked.current = -1;
        release();
    }

    const filtering = actor !== 'all' || result !== 'all' || query !== '';

    function toggle(id: number) {
        setOpen((before) => {
            const next = new Set(before);
            if (next.has(id)) {
                next.delete(id);
            } else {
                next.add(id);
            }
            return next;
        });
    }

    return (
        <>
            <PageHeader title="Diary" description={roomy && about} />

            {entries.length === 0 && !filtering && !loading && run ? (
                <FirstRunEmpty run={run} art="diary" title="A quiet diary">
                    Everything you and Sokmo do will show here.
                </FirstRunEmpty>
            ) : entries.length === 0 && !filtering && !loading ? (
                <EmptyState
                    art="diary"
                    title="A quiet diary"
                    action={<EmptyStateAction href="/sites">View sites</EmptyStateAction>}
                >
                    Deploys, rollbacks, token changes and visits of AI clients will appear here.
                </EmptyState>
            ) : (
                <div className="flex flex-col gap-3.5">
                    {activity.total > 0 && (
                        <Card
                            as="section"
                            aria-labelledby="activity-title"
                            className="max-sm:flex max-sm:items-center max-sm:gap-3 max-sm:pr-4"
                        >
                            <CardHeader
                                className="max-sm:shrink-0 max-sm:flex-col max-sm:items-start max-sm:gap-y-1 max-sm:border-0! max-sm:py-2.5!"
                                id="activity-title"
                                title="Activity"
                                icon="diary"
                                description={roomy && `per day, last ${DAYS} days`}
                                actions={
                                    <span className="num text-[11.5px] text-fg-muted max-sm:text-[12px]">
                                        <b className="font-medium text-fg">{formatNumber(activity.total)}</b>{' '}
                                        {pluralWord(activity.total, 'entry', 'entries')}
                                        {activity.bad > 0 && (
                                            <>
                                                <span className="max-sm:sr-only">{' · '}</span>
                                                <span className="text-danger-fg max-sm:block">
                                                    {formatNumber(activity.bad)} failed or denied
                                                </span>
                                            </>
                                        )}
                                    </span>
                                }
                            />
                            <div className="px-4 pb-3.5 max-sm:min-w-0 max-sm:flex-1 max-sm:px-0 max-sm:py-3">
                                <Bars
                                    label={`Diary entries per day for the last ${DAYS} days: ${formatNumber(activity.total)} in all, ${formatNumber(activity.bad)} failed or denied`}
                                    height={roomy ? 44 : 32}
                                    data={activity.data}
                                    axis={roomy ? [activity.data[0]?.detail ?? '', 'today'] : undefined}
                                />
                            </div>
                        </Card>
                    )}

                    <section aria-label="Diary entries" className="flex flex-col gap-3">
                        <div role="search" className="flex flex-wrap items-center gap-2">
                            <label className="bar-field relative flex min-w-0 flex-[1_1_220px]">
                                <span className="sr-only">Search the diary</span>
                                <Search
                                    size={14}
                                    aria-hidden="true"
                                    className="pointer-events-none absolute top-1/2 left-2.5 -translate-y-1/2 text-fg-2"
                                />
                                <input
                                    ref={searchRef}
                                    type="search"
                                    maxLength={200}
                                    value={query}
                                    onChange={(event) => filter(actor, result, event.target.value, 250)}
                                    placeholder="Search by site, server, token or action"
                                    aria-keyshortcuts={ariaKeys('/')}
                                    autoComplete="off"
                                    spellCheck={false}
                                    className={cn(control, 'pl-8')}
                                />
                            </label>
                            <FilterSheet
                                title="Filter the diary"
                                about={about}
                                on={Number(actor !== 'all') + Number(result !== 'all')}
                            >
                                <Segmented
                                    label="Who"
                                    options={actorFilters}
                                    value={actor}
                                    onChange={(value) => filter(value, result, query)}
                                />
                                <Segmented
                                    label="Result"
                                    options={resultFilters}
                                    value={result}
                                    onChange={(value) => filter(actor, value, query)}
                                />
                            </FilterSheet>
                        </div>
                        <p role="status" className="sr-only">
                            {loading ? 'Loading entries…' : `${plural(counted, 'entry', 'entries')} shown.`}
                        </p>

                        {entries.length === 0 ? (
                            <EmptyState
                                art="search"
                                title="Nothing matches"
                                action={
                                    <EmptyStateAction onClick={() => filter('all', 'all', '')}>
                                        Clear the filters
                                    </EmptyStateAction>
                                }
                            >
                                <span className="[overflow-wrap:anywhere]">
                                    Nothing in the diary matches
                                    {query ? ` “${query}”` : ' these filters'}.
                                </span>
                            </EmptyState>
                        ) : (
                            <Card className="px-2 pb-2">
                                {waiting > 0 && (
                                    <div className="pointer-events-none sticky top-[calc(var(--stuck-top)+2.75rem)] z-20 flex h-0 justify-center">
                                        <NewPill
                                            count={waiting}
                                            more={lost && next !== null}
                                            noun={pluralWord(waiting, 'entry', 'entries')}
                                            to="top"
                                            onClick={showNew}
                                            className="pointer-events-auto shrink-0"
                                        />
                                    </div>
                                )}
                                <div
                                    ref={listRef}
                                    tabIndex={-1}
                                    className={cn(
                                        'relative scroll-mt-(--stuck-top) outline-none',
                                        // The browser would hold on to the old rows when new ones come in above them.
                                        held === null && '[overflow-anchor:none]',
                                    )}
                                >
                                    {days.map((day) => (
                                        <section
                                            key={day.key}
                                            aria-labelledby={`day-${day.key}`}
                                            className="flex flex-col"
                                        >
                                            <DayHeading
                                                id={`day-${day.key}`}
                                                item={day.key}
                                                label={day.label}
                                                count={day.rows.length}
                                            />
                                            <ol className="flex flex-col">
                                                {day.rows.map(({ entry, index }) => (
                                                    <DiaryRow
                                                        key={entry.id}
                                                        entry={entry}
                                                        href={links[index]}
                                                        open={open.has(entry.id)}
                                                        onToggle={() => toggle(entry.id)}
                                                        onPick={roomy ? undefined : () => showEntry(entry)}
                                                        {...nav.rowProps(index)}
                                                    />
                                                ))}
                                            </ol>
                                        </section>
                                    ))}
                                    {next && !lost && (
                                        <div
                                            data-item="more"
                                            className="mt-1 flex items-center gap-3 border-t border-line px-2 pt-3 pb-1"
                                        >
                                            <Button variant="default" size="sm" onClick={loadOlder} disabled={loading}>
                                                Load older
                                            </Button>
                                            <span className="num text-[11px] text-fg-subtle">
                                                {formatNumber(entries.length)} shown
                                            </span>
                                        </div>
                                    )}
                                </div>
                            </Card>
                        )}
                    </section>
                    <EntrySheet entry={shownEntry} onClose={() => showEntry(null)} />
                </div>
            )}
        </>
    );
}

/** The whole entry on a phone, where its row has two lines. */
function EntrySheet({ entry, onClose }: { entry: AuditEntry | null; onClose: () => void }) {
    const href = entry && linkFor(entry);
    return (
        <Dialog
            open={entry !== null}
            onClose={onClose}
            title={entry && `${entry.actor_name} ${sentence(entry)}`}
            description={entry && metaLine(entry)}
            closeButton
        >
            {entry && <EntryFacts entry={entry} />}
            {entry && href && (
                <div className="flex justify-end">
                    <Button href={href}>{openWord[entry.target_type ?? ''] ?? 'Open'}</Button>
                </div>
            )}
        </Dialog>
    );
}

function DayHeading({ id, item, label, count }: { id: string; item: string; label: string; count: number }) {
    const { mark, head, stuck } = useStuck<HTMLHeadingElement>();
    return (
        <>
            <div ref={mark} aria-hidden="true" />
            <h2
                ref={head}
                id={id}
                data-item={item}
                className={cn(
                    'sticky top-[var(--stuck-top)] z-10 -mx-2 flex items-center justify-between rounded-t-lg bg-panel px-4 pt-3.5 pb-1.5 transition-shadow duration-150 max-lg:[@media(height<30rem)]:static',
                    stuck && 'shadow-stuck',
                )}
            >
                <span className="lbl">{label}</span>
                <span className="lbl num tracking-normal normal-case">{formatNumber(count)}</span>
            </h2>
        </>
    );
}

interface DiaryRowProps {
    entry: AuditEntry;
    href: string | null;
    open: boolean;
    onToggle: () => void;
    /** On a phone the row opens its entry in a sheet. */
    onPick?: () => void;
    'data-kbd-active'?: true;
    ref?: (node: HTMLElement | null) => void;
}

const resultChip: Partial<Record<Tone, string>> = {
    bad: 'bg-danger-muted text-danger-fg',
    warn: 'bg-attention-muted text-attention-fg',
    done: 'bg-raised text-fg-2',
    neutral: 'bg-raised text-fg-muted',
    info: 'bg-info-muted text-info-fg',
};

/** Whether an entry has more to say than its sentence. */
const hasMore = (entry: AuditEntry) =>
    ['denied', 'failed'].includes(resultKind(entry.result)) || Boolean(entry.meta?.changed);

function DiaryRow({ entry, href, open, onToggle, onPick, ...keys }: DiaryRowProps) {
    const tone = resultTone(entry.result);
    const expandable = hasMore(entry);
    const text = sentence(entry);
    const detailsId = `diary-${entry.id}-details`;
    const meta = metaLine(entry);
    const chip = tone !== 'ok' && (
        <span
            className={cn(
                'inline-flex h-[18px] items-center gap-1.5 rounded-full px-1.5 text-[11px] font-medium capitalize',
                resultChip[tone],
            )}
        >
            <i aria-hidden="true" className="size-1.5 rounded-full bg-current" />
            {entry.result.replace(/_/g, ' ')}
        </span>
    );
    if (onPick) {
        return (
            <li {...keys} data-item={entry.id} className="-mx-2">
                <PhoneRow
                    lead={<DiaryChip entry={{ actor_type: entry.actor_type, text }} />}
                    // What happened comes first: a long name would leave no room for it.
                    title={
                        <span className="inline-block max-w-full truncate align-top first-letter:uppercase">
                            {text}
                        </span>
                    }
                    line={[entry.actor_name, meta]
                        .filter((part, index, all) => all.indexOf(part) === index)
                        .join(' · ')}
                    end={<Time at={entry.created_at} mode="short" className="num text-[11px]" />}
                    lineEnd={chip}
                    onClick={onPick}
                />
            </li>
        );
    }
    const body = (
        <>
            <strong className="font-semibold text-fg">{entry.actor_name}</strong> {noBreakIdents(text)}
        </>
    );

    return (
        <li {...keys} data-item={entry.id} className="kbd-row relative rounded-md">
            <div className="ui-lift grid grid-cols-[28px_minmax(0,1fr)_auto] items-start gap-x-[11px] rounded-md px-2 py-[9px] hover:bg-hover">
                <DiaryChip entry={{ actor_type: entry.actor_type, text }} />
                <div className="min-w-0">
                    <p className="text-[12.5px] leading-[1.35] text-fg [overflow-wrap:anywhere]">
                        {href ? (
                            <Link href={href} className="stretch-link hover:underline hover:decoration-line-strong">
                                {body}
                            </Link>
                        ) : (
                            body
                        )}
                    </p>
                    <div className="mt-[3px] flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
                        {meta && (
                            <p className="min-w-0 truncate text-[11.5px] text-fg-subtle" title={meta}>
                                {meta}
                            </p>
                        )}
                        {chip}
                        {expandable && (
                            <button
                                type="button"
                                onClick={onToggle}
                                aria-expanded={open}
                                aria-controls={detailsId}
                                className="tap-compact relative z-[1] -my-1 inline-flex h-6 items-center gap-0.5 rounded-sm px-1 text-[11.5px] text-fg-muted hover:bg-hover hover:text-fg pointer-coarse:h-8"
                            >
                                <ChevronRight
                                    size={12}
                                    aria-hidden="true"
                                    className={cn('ui-chevron', open && 'rotate-90')}
                                />
                                details
                            </button>
                        )}
                    </div>
                </div>
                <Time
                    at={entry.created_at}
                    mode="short"
                    className="num pt-px text-[11px] whitespace-nowrap text-fg-subtle"
                />
            </div>
            {expandable && open && (
                <div
                    id={detailsId}
                    className="mx-2 mb-2 flex flex-col gap-2 rounded-md border border-line bg-sunken px-3 py-2.5 sm:ml-[47px]"
                >
                    <EntryFacts entry={entry} />
                </div>
            )}
        </li>
    );
}

/** What a call carried: the token, the scope it needed against the one it held, where from. */
function EntryFacts({ entry }: { entry: AuditEntry }) {
    const meta = entry.meta ?? {};
    const rows: Array<{ label: string; value: ReactNode }> = [];
    const token = meta.token_name ?? (entry.actor_type === 'agent' ? entry.actor_name : null);
    if (token) {
        rows.push({
            label: 'Token',
            value: <span className="font-mono">{token}</span>,
        });
    }
    rows.push({
        label: entry.actor_type === 'agent' ? 'MCP tool' : 'Action',
        value: <span className="font-mono">{entry.action}</span>,
    });
    if (entry.target) {
        rows.push({
            label: 'Target',
            value: <span className="font-mono">{entry.target}</span>,
        });
    }
    if (meta.changed) rows.push({ label: 'Changed', value: meta.changed.join(', ') });
    if (meta.names) {
        const labels: Record<string, string> = { 'site.delete': 'Databases', 'backup.check': 'Backups' };
        const label = labels[entry.action] ?? (entry.action.startsWith('backup.') ? 'Sites' : 'Moved');
        rows.push({ label, value: meta.names.join(', ') });
    }
    if (meta.required_scope || meta.held_scope) {
        rows.push({
            label: 'Scope',
            value: (
                <span>
                    needed{' '}
                    <strong className="font-mono font-medium text-fg">{meta.required_scope ?? <Unknown />}</strong>,
                    held{' '}
                    <strong className="font-mono font-medium text-danger-fg">{meta.held_scope ?? <Unknown />}</strong>
                </span>
            ),
        });
    }
    if (meta.step) {
        rows.push({ label: 'Step', value: meta.step });
    }
    if (meta.reason) {
        rows.push({ label: 'Reason', value: meta.reason });
    }
    if (meta.ip) {
        rows.push({
            label: 'From',
            value: <Ident kind="ip" value={meta.ip} showCopy />,
        });
    }
    rows.push({
        label: 'When',
        value: <Time at={entry.created_at} mode="date" />,
    });
    const thin =
        hasMore(entry) &&
        !meta.required_scope &&
        !meta.held_scope &&
        !meta.ip &&
        !meta.reason &&
        !meta.step &&
        !meta.names &&
        !meta.changed;

    return (
        <>
            <dl className="grid grid-cols-[5.5rem_minmax(0,1fr)] gap-x-3 gap-y-1.5 text-[12px]">
                {rows.map((row) => (
                    <Fragment key={row.label}>
                        <dt className="lbl pt-0.5">{row.label}</dt>
                        <dd className="min-w-0 text-fg [overflow-wrap:anywhere]">{row.value}</dd>
                    </Fragment>
                ))}
            </dl>
            {thin && (
                <p className="text-[11.5px] text-fg-subtle">Sokmo recorded no scope, IP or reason for this entry.</p>
            )}
            {entry.actor_type === 'agent' && resultKind(entry.result) === 'denied' && (
                <p className="text-[11.5px] text-fg-muted">
                    To allow it, make a token with a wider scope on the{' '}
                    <Link href="/agents" className="font-medium text-accent-fg hover:underline">
                        AI clients
                    </Link>{' '}
                    page.
                </p>
            )}
        </>
    );
}
