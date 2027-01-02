import { DatabaseChoice } from '@/components/database/DatabaseChoice';
import { Field } from '@/components/Field';
import { Picker } from '@/components/Picker';
import { ServerRoom } from '@/components/ServerRoom';
import { DatabaseUser } from '@/components/SiteUser';
import { databaseWarning, newDatabaseNames } from '@/lib/databaseChoice';
import { programNames } from '@/lib/databasePrograms';
import { databaseFields, isReady } from '@/lib/newSite';
import type { ServerOption } from '@/types/models';
import type { NewSite } from './useNewSite';

function DatabaseServerField({ site, server }: { site: NewSite; server: ServerOption }) {
    const { form, errors, database_servers, runtime, database, silence } = site;
    return (
        <Field
            label="Database server"
            error={errors.database_server_id}
            hint={silence.host === errors.database_server_id ? undefined : silence.host}
        >
            {({ id, describedBy, invalid }) => (
                <>
                    <Picker
                        label="Database server"
                        id={id}
                        describedBy={describedBy}
                        invalid={invalid}
                        value={site.host?.id}
                        searchPlaceholder="Find a server"
                        options={database_servers.map((host) => ({
                            value: host.id,
                            label: host.name,
                            disabled: !isReady(host),
                            detail: host.unreachable && <ServerRoom server={host} />,
                            hint:
                                [
                                    host.id === server.database_server_id &&
                                        database_servers.length > 1 &&
                                        `goes with ${server.name}`,
                                    programNames(host.databases?.programs).join(', '),
                                ]
                                    .filter(Boolean)
                                    .join(' · ') || undefined,
                        }))}
                        onChange={(next) => {
                            form.clearErrors(...databaseFields);
                            form.setData('database_server_id', next);
                        }}
                    />
                    {database.kind !== 'sqlite' && (
                        <p className="text-xs leading-relaxed text-fg-muted">
                            {runtime === 'go' && database.kind !== null && database.kind !== 'postgresql'
                                ? `Laravel for Go needs a private network to ${newDatabaseNames[database.kind]}. Setup tests it.`
                                : 'Private network if reachable. Otherwise over the internet, encrypted.'}
                        </p>
                    )}
                </>
            )}
        </Field>
    );
}

/** Which database the site gets, and where it is. */
export function DatabaseFields({ site, server }: { site: NewSite; server: ServerOption }) {
    const { form, errors, database_servers, database, runtime, start } = site;
    const { place, user } = database;
    return (
        <DatabaseChoice
            site={site.name}
            app={site.app}
            wish={database.wish}
            cards={database.cards}
            value={database.kind}
            onChange={(kind) => {
                form.clearErrors(...databaseFields);
                form.setData((data) => ({
                    ...data,
                    ...(place === 'none' && start.databaseOn(server.id)),
                    database_kind: kind,
                    database_version: null,
                }));
            }}
            host={database.keeper}
            server={site.host}
            place={place}
            places={database.places}
            onPlace={(next) => {
                form.clearErrors(...databaseFields);
                form.setData((data) => ({
                    ...data,
                    database: next,
                    database_server_id:
                        (next === 'server' && !start.fromHost?.unreachable && database_servers.find(isReady)?.id) ||
                        null,
                }));
            }}
            user={
                user !== null && (
                    <DatabaseUser
                        name={user}
                        error={errors.database_user ?? database.userError}
                        change={(database_user) => {
                            form.clearErrors('database_user');
                            form.setData('database_user', database_user);
                        }}
                    />
                )
            }
            picker={
                place === 'server' && database_servers.length > 0 ? (
                    <DatabaseServerField site={site} server={server} />
                ) : undefined
            }
            programs={database.programs}
            version={database.version}
            onVersion={(version) => {
                form.clearErrors('database_version');
                form.setData('database_version', version);
            }}
            warning={databaseWarning(site.reading.project, runtime, database.kind)}
            error={
                errors.database ??
                errors.database_kind ??
                (place === 'server' && database_servers.length ? undefined : errors.database_server_id)
            }
            versionError={errors.database_version}
        />
    );
}
