import { Card, CardHeader } from '@/components/Card';
import { Field, TextInput } from '@/components/Field';
import { named, Picker } from '@/components/Picker';
import { SiteNameField } from '@/components/SiteSettingsFields';
import { DnsHelp } from '@/components/SiteSource';
import { SiteUser } from '@/components/SiteUser';
import { slugify } from '@/lib/newSite';
import { domainFrom } from '@/lib/validate';
import type { ServerOption } from '@/types/models';
import { AdvancedFields } from './AdvancedFields';
import { ServerField } from './ServerField';
import type { NewSite } from './useNewSite';

function AddressField({ site }: { site: NewSite }) {
    const { form, domain, setAddress, server } = site;
    return (
        <div className="grid gap-2.5">
            <Field label="Web address" error={form.errors.domain}>
                {({ id, describedBy, invalid }) => (
                    <TextInput
                        id={id}
                        mono
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        value={domain}
                        onChange={(event) => setAddress(event.target.value.trim().toLowerCase())}
                        onBlur={(event) => {
                            const typed = domainFrom(event.target.value);
                            // setData, not set: re-checking here could remove an error
                            // line and move the submit button under the pointer.
                            if (typed !== domain) {
                                form.setData('domain', typed);
                            }
                        }}
                        placeholder="shop.example.com"
                        autoComplete="off"
                        autoCapitalize="none"
                        spellCheck={false}
                        required
                    />
                )}
            </Field>
            <DnsHelp
                server={form.data.server_id}
                domain={site.address}
                ip={server?.ip_address ?? ''}
                temporary={site.temporary}
                fill={setAddress}
            />
        </div>
    );
}

function ProjectField({ site }: { site: NewSite }) {
    const { form, projects, project_id } = site;
    return (
        <Field label="Project" error={site.errors.project_id}>
            {({ id, describedBy, invalid }) => (
                <Picker
                    label="Project"
                    id={id}
                    describedBy={describedBy}
                    invalid={invalid}
                    value={project_id}
                    searchPlaceholder="Find a project"
                    options={named(projects)}
                    onChange={(project) => {
                        form.clearErrors('project_id');
                        form.setData('project_id', project);
                    }}
                />
            )}
        </Field>
    );
}

/** The name of the site, which is also its folder, and the Linux user it runs as. */
function NameFields({ site }: { site: NewSite }) {
    const { form, errors, server, name, nameError } = site;
    return (
        <div className="grid grid-cols-1 items-start gap-x-4 gap-y-5 sm:grid-cols-2">
            <SiteNameField
                value={site.draft}
                onChange={(value) => {
                    if (site.onTemporary) form.clearErrors('domain');
                    site.set('name', value);
                }}
                normalize={slugify}
                error={form.errors.name ?? nameError}
                hint={
                    <span aria-live="polite" className="inline-block max-w-2xl [overflow-wrap:anywhere]">
                        {name && (
                            <>
                                Site name <code className="text-fg">{name}</code> ·{' '}
                            </>
                        )}
                        {name && !nameError ? (
                            <>
                                permanent folder <code>{name}/</code> · units <code>{name}-*</code>
                            </>
                        ) : (
                            'Use lowercase letters, digits and single hyphens.'
                        )}
                    </span>
                }
            />
            <SiteUser
                key={form.data.server_id}
                name={site.user_name}
                shareWith={form.data.share_with}
                users={server?.site_users ?? []}
                refusal={server?.users_refusal}
                hasServer={server !== undefined}
                error={errors.user_name ?? errors.share_with ?? site.userError}
                change={(user_name, share_with) => {
                    form.clearErrors('user_name', 'share_with');
                    form.setData((data) => ({ ...data, user_name, share_with }));
                }}
            />
        </div>
    );
}

export function DetailsCard({
    site,
    servers,
    hidesDatabaseServers,
}: {
    site: NewSite;
    servers: ServerOption[];
    hidesDatabaseServers: boolean;
}) {
    return (
        <Card as="section" aria-labelledby="site-details-title" className="max-xl:order-2">
            <CardHeader id="site-details-title" title="Site details" icon="site" />
            <div className="flex flex-col">
                <div className="flex flex-col gap-5 border-t border-line px-4 pt-3 pb-5">
                    <ServerField site={site} servers={servers} hidesDatabaseServers={hidesDatabaseServers} />
                    <AddressField site={site} />
                    {site.showProject && site.server && <ProjectField site={site} />}
                    <NameFields site={site} />
                    <AdvancedFields site={site} />
                </div>
            </div>
        </Card>
    );
}
