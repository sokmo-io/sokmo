import { FormLayout, Context } from '@/layouts/FormLayout';
import { usePage } from '@inertiajs/react';
import { Card, CardHeader } from '@/components/Card';
import { SettingsLayout } from '@/layouts/SettingsLayout';
import type { TeamRole } from '@/types/shared';

export default function Team({ members }: { members: { name: string; role: TeamRole }[] }) {
    const { team, teams } = usePage().props;
    return (
        <SettingsLayout title="Team" description="Who is in this workspace, and what each person can change.">
            <FormLayout
                asideAt="2xl"
                aside={
                    <Context icon="user" title="Your access">
                        <p className="text-fg">
                            <span className="capitalize">
                                {teams?.find((item) => item.id === team?.id)?.role ?? 'member'}
                            </span>{' '}
                            of {team?.name}
                        </p>
                        <p>
                            Switching workspaces changes which servers, sites, tokens and alerts you can see. Only
                            owners and admins can change server settings.
                        </p>
                    </Context>
                }
            >
                <Card>
                    <CardHeader icon="team" title={team?.name ?? 'Team'} description="Members and roles" />
                    <ul className="divide-y divide-line-muted border-t border-line">
                        {members.map((member, i) => (
                            <li key={i} className="flex items-center justify-between gap-4 px-4 py-3 text-ui">
                                <span className="[overflow-wrap:anywhere]">{member.name}</span>
                                <span className="text-xs text-fg-muted capitalize">{member.role}</span>
                            </li>
                        ))}
                    </ul>
                </Card>
            </FormLayout>
        </SettingsLayout>
    );
}
