import { Tip } from '@/components/Tip';
import { FormLayout, Context } from '@/layouts/FormLayout';
import { usePage } from '@inertiajs/react';
import { Card, CardHeader } from '@/components/Card';
import { SettingsLayout } from '@/layouts/SettingsLayout';
import type { TeamRole } from '@/types/shared';

const permissions: Record<TeamRole, string> = {
    owner: 'All admin permissions, plus pinning SSH host keys, confirming server reports and adding root SSH keys.',
    admin: 'Deploy and manage sites, servers, access tokens and notification channels.',
    deployer: 'View sites and servers, deploy, roll back releases and restart processes.',
    viewer: 'View sites, servers and deployments without deploying or changing settings.',
};

function Role({ role }: { role: TeamRole }) {
    return (
        <Tip text={permissions[role]}>
            <span className="capitalize">{role}</span>
        </Tip>
    );
}

export default function Team({ members }: { members: { name: string; role: TeamRole }[] }) {
    const { team, teams } = usePage().props;
    const role = teams?.find((item) => item.id === team?.id)?.role;
    return (
        <SettingsLayout title="Team" description="Who is in this workspace, and what each person can change.">
            <FormLayout
                asideAt="2xl"
                aside={
                    <Context icon="user" title="Your access">
                        <p className="text-fg">
                            {role ? <Role role={role} /> : 'Member'} of {team?.name}
                        </p>
                        <p>
                            Switching workspaces changes which servers, sites, tokens and alerts you can see. Only
                            owners and admins can change server settings.
                        </p>
                        <div className="touch-only space-y-2">
                            {Object.entries(permissions).map(([name, description]) => (
                                <p key={name}>
                                    <strong className="font-medium text-fg capitalize">{name}</strong> · {description}
                                </p>
                            ))}
                        </div>
                    </Context>
                }
            >
                <Card>
                    <CardHeader icon="team" title={team?.name ?? 'Team'} description="Members and roles" />
                    <ul className="divide-y divide-line-muted border-t border-line">
                        {members.map((member, i) => (
                            <li key={i} className="flex items-center justify-between gap-4 px-4 py-3 text-ui">
                                <span className="[overflow-wrap:anywhere]">{member.name}</span>
                                <span className="text-xs text-fg-muted">
                                    <Role role={member.role} />
                                </span>
                            </li>
                        ))}
                    </ul>
                </Card>
            </FormLayout>
        </SettingsLayout>
    );
}
