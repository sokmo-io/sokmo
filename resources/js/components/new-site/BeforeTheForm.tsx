import { Link } from '@inertiajs/react';

import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { Icon } from '@/components/Icon';
import { RepositoryPicker } from '@/components/SiteSource';
import { plural } from '@/lib/format';
import { Context, FormLayout } from '@/layouts/FormLayout';
import type { NewSite } from './useNewSite';

export function NoServer({ onlyDatabases, closedPanel }: { onlyDatabases: boolean; closedPanel?: string | null }) {
    if (closedPanel) {
        return (
            <EmptyState
                art="servers"
                title="New sites are turned off on the server that runs Sokmo"
                action={<EmptyStateAction href="/servers/create">Add a server</EmptyStateAction>}
            >
                Add another server or turn on “New sites” in{' '}
                <Link href={`/servers/${closedPanel}/settings`} className="tap-compact text-fg underline">
                    server settings
                </Link>
                .
            </EmptyState>
        );
    }
    return (
        <EmptyState
            art="servers"
            title={onlyDatabases ? 'Add an app server' : 'Add a server first'}
            guide="connect-server"
            action={<EmptyStateAction href="/servers/create">Add a server</EmptyStateAction>}
        >
            {onlyDatabases && 'Database only servers can’t host sites. '}
            Choose App or App + database to host a site.
        </EmptyState>
    );
}

/** GitHub comes back here, so it takes along what is known already. */
export function NoGitHub({ site }: { site: NewSite }) {
    const { start, form, domain } = site;
    const query = new URLSearchParams({ new_site: 'true' });
    const wanted = form.data.server_id || start.from?.id;
    if (wanted) query.set('server', wanted);
    if (start.fromHost) query.set('database_server', start.fromHost.id);
    if (domain) query.set('domain', domain);
    return (
        <EmptyState
            art="sites"
            title="Deploy from GitHub"
            guide="connect-github"
            action={<EmptyStateAction href={'/github?' + query}>Connect GitHub</EmptyStateAction>}
        >
            Give Sokmo access to the repositories you want to deploy.
        </EmptyState>
    );
}

export function ChooseRepository({ site }: { site: NewSite }) {
    const { server, start } = site;
    return (
        <FormLayout
            aside={
                <Context icon="github" title="What comes next">
                    <ol className="grid gap-3">
                        {(
                            [
                                [
                                    'github',
                                    'Choose the repository',
                                    'Sokmo reads its branch, build workflow and framework.',
                                ],
                                ['domain', 'Choose the web address', 'Sokmo checks DNS and shows the record to add.'],
                                ['rocket', 'Create the site', 'Then add your app’s keys and deploy the latest build.'],
                            ] as const
                        ).map(([icon, title, detail], index) => (
                            <li key={title} className="flex gap-3">
                                <Icon
                                    name={icon}
                                    size={16}
                                    className={'mt-0.5 shrink-0 ' + (index === 0 ? 'text-accent-fg' : 'text-fg-muted')}
                                />
                                <span>
                                    <span className={index === 0 ? 'text-fg' : 'text-fg-2'}>{title}</span>
                                    <span className="block">{detail}</span>
                                </span>
                            </li>
                        ))}
                    </ol>
                    <p className="border-t border-line pt-3">
                        {server
                            ? 'Server · ' + server.name
                            : start.ready.length
                              ? plural(start.ready.length, 'server') + ' ready'
                              : (start.noAnswer ?? 'Finish setting up a server before creating the site.')}
                    </p>
                </Context>
            }
        >
            <RepositoryPicker choose={site.chooseRepository} />
        </FormLayout>
    );
}
