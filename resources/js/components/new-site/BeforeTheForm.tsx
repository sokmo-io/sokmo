import { EmptyState, EmptyStateAction } from '@/components/EmptyState';
import { RepositoryPicker } from '@/components/SiteSource';
import { Context, FormLayout } from '@/layouts/FormLayout';
import type { NewSite } from './useNewSite';

export function NoServer({ onlyDatabases }: { onlyDatabases: boolean }) {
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
    if (form.data.server_id) query.set('server', form.data.server_id);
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
                <Context icon="github" title="Three steps">
                    <ol className="grid gap-3">
                        {[
                            ['Choose the repository', 'Sokmo reads its branch, build workflow and framework.'],
                            ['Choose the web address', 'Sokmo checks DNS and shows the record to add.'],
                            ['Create the site', 'Then add your app’s keys and deploy the latest build.'],
                        ].map(([title, detail], index) => (
                            <li key={title} className="flex gap-3">
                                <span
                                    className={
                                        'grid size-5 shrink-0 place-items-center rounded-full font-mono text-[10.5px] ring-1 ring-inset ' +
                                        (index === 0
                                            ? 'bg-accent-muted text-accent-fg ring-accent/40'
                                            : 'text-fg-muted ring-line')
                                    }
                                >
                                    {index + 1}
                                </span>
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
                              ? start.ready.length + ' servers ready'
                              : 'Finish setting up a server before creating the site.'}
                    </p>
                </Context>
            }
        >
            <RepositoryPicker choose={site.chooseRepository} />
        </FormLayout>
    );
}
