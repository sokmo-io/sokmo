import { Button } from '@/components/Button';
import { Field, ValidationMessage } from '@/components/Field';
import { Icon, type IconSource } from '@/components/Icon';
import { Alert } from '@/components/icons';
import { partName } from '@/components/icons/Chips';
import { Picker } from '@/components/Picker';
import { ServerRoom } from '@/components/ServerRoom';
import { plural } from '@/lib/format';
import { databaseFields, isReady } from '@/lib/newSite';
import { roomiest } from '@/lib/serverRoom';
import type { PublicId, ServerOption } from '@/types/models';
import type { NewSite } from './useNewSite';

const databaseNote = 'Servers that only run databases can’t host sites, so they are not listed.';

const serverState: Record<string, string> = {
    waiting: 'Waiting for setup',
    provisioning: 'still setting up',
    failed: 'setup failed',
};

/** What a new PHP site means for the server: nothing, an installation first, no room, or that it cannot go there. */
function PhpOnServer({ server, version, full }: { server: ServerOption; version: string | null; full?: string }) {
    const warning = server.php_problem ?? full;
    if (warning)
        return (
            <p role="status" className="flex items-start gap-2 text-xs leading-5 text-fg-2">
                <Alert size={16} aria-hidden="true" className="mt-0.5 shrink-0 text-attention-fg" />
                <span className="min-w-0 [overflow-wrap:anywhere]">{warning}</span>
            </p>
        );
    if (!version || server.php_versions?.includes(version)) return null;
    return (
        <p className="max-w-2xl text-xs leading-relaxed text-fg-muted [overflow-wrap:anywhere]">
            The setup installs PHP {version} on {server.name} first, unless it is there. That takes about a minute.
        </p>
    );
}

/** An answer that is known already, with the way to change it. */
function Known({
    id,
    name,
    icon,
    change,
    onChange,
}: {
    id?: string;
    name: string;
    icon: IconSource;
    change: string;
    onChange: () => void;
}) {
    return (
        <div className="flex min-h-10 min-w-0 items-center gap-2.5 rounded-lg border border-line bg-subtle py-1.5 pr-1.5 pl-3">
            <Icon name={icon} size={16} className="shrink-0 text-fg-2" />
            <span className="min-w-0 flex-1 truncate text-ui font-medium text-fg" title={name}>
                {name}
            </span>
            <Button
                id={id}
                type="button"
                size="sm"
                variant="default"
                aria-label={`${name}. ${change}`}
                onClick={onChange}
            >
                Change
            </Button>
        </div>
    );
}

/** The servers of the picker: the one with the most room first, and only those that can use a database server. */
function serversFor({ php, form, start, redisOn }: NewSite, servers: ServerOption[]) {
    const { fromHost, ready } = start;
    // A chosen project keeps the suggestion inside it.
    const suitable = ready.filter((one) => !(php && (one.php_problem ?? redisOn(one).phpFull)));
    const suggested = roomiest(
        form.data.project_id ? suitable.filter((one) => one.project_id === form.data.project_id) : suitable,
    );
    const offered = fromHost ? servers.filter((one) => one.project_id === fromHost.project_id) : servers;
    const listed =
        suggested && offered.includes(suggested) ? [suggested, ...offered.filter((one) => one !== suggested)] : offered;
    return { listed, suggested };
}

export function ServerField({
    site,
    servers,
    hidesDatabaseServers,
}: {
    site: NewSite;
    servers: ServerOption[];
    /** Some servers of the team only keep databases, so they are not in the list. */
    hidesDatabaseServers: boolean;
}) {
    const { start, form, set, php, php_version, server, projects, showProject, onTemporary, opened } = site;
    const { fromServer, ready } = start;
    const warning = php && server && !form.errors.server_id && (
        <PhpOnServer server={server} version={php_version} full={site.redis.phpFull} />
    );
    if (servers.length === 1 && ready.length === 1 && form.data.server_id === ready[0].id) {
        return (
            <>
                {form.errors.server_id && <ValidationMessage>{form.errors.server_id}</ValidationMessage>}
                {hidesDatabaseServers && <p className="text-xs text-fg-muted">{databaseNote}</p>}
                {warning}
            </>
        );
    }
    const { listed, suggested } = serversFor(site, servers);
    const mixed = new Set(servers.map((one) => one.web_server)).size > 1;
    const known = !opened.otherServer && server?.id === fromServer?.id && !form.errors.server_id ? server : undefined;

    function choose(next: PublicId) {
        form.setData((data) => ({ ...data, ...start.databaseOn(next) }));
        form.clearErrors(...databaseFields);
        set('server_id', next);
        // The users belong to a server, so only the wish for one stays.
        set('share_with', form.data.share_with === null ? null : '');
        form.clearErrors('name', 'share_with', 'user_name', 'server_id', ...(onTemporary ? (['domain'] as const) : []));
    }

    const hint = ready.length
        ? undefined
        : (start.noAnswer ?? 'None of your servers is ready yet. Open Servers to finish setup.');

    return (
        <Field label="Server" error={form.errors.server_id} hint={hint === form.errors.server_id ? undefined : hint}>
            {({ id, describedBy, invalid }) => (
                <>
                    {known ? (
                        <Known
                            id={id}
                            name={known.name}
                            icon="server"
                            change="Choose another server"
                            onChange={opened.chooseServer}
                        />
                    ) : (
                        <Picker
                            label="Server"
                            id={id}
                            describedBy={describedBy}
                            invalid={invalid}
                            value={server?.id}
                            placeholder="Pick a ready server"
                            searchPlaceholder="Find a server"
                            note={hidesDatabaseServers && databaseNote}
                            options={listed.map((server) => ({
                                value: server.id,
                                label: server.name,
                                badge: server === suggested ? 'suggested' : undefined,
                                hint:
                                    [
                                        // First, because a long project name is cut off.
                                        !server.unreachable &&
                                            (isReady(server)
                                                ? php && server.php_problem
                                                    ? 'Not ready for PHP'
                                                    : php && site.redisOn(server).phpFull
                                                      ? 'No room for more PHP sites'
                                                      : server.sites !== undefined && plural(server.sites, 'site')
                                                : (serverState[server.status ?? ''] ?? server.status)),
                                        mixed && server.web_server && partName(server.web_server),
                                        showProject && projects.find((p) => p.id === server.project_id)?.name,
                                    ]
                                        .filter(Boolean)
                                        .join(' · ') || undefined,
                                detail: (server.unreachable || (isReady(server) && server.sites !== undefined)) && (
                                    <span className="grid gap-1">
                                        {server === suggested && (
                                            <span className="text-[11.5px] leading-4 text-fg-muted">
                                                Most free memory
                                            </span>
                                        )}
                                        <ServerRoom server={server} />
                                    </span>
                                ),
                                disabled: !isReady(server),
                            }))}
                            onChange={choose}
                        />
                    )}
                    {warning}
                </>
            )}
        </Field>
    );
}
