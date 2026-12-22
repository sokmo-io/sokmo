import type { TeamRole } from '@/types/shared';

/** What each role may do, in one line. */
export const roles: Record<TeamRole, string> = {
    owner: 'Everything an admin can do, and manage owners, admins, SSH host keys and root SSH keys.',
    admin: 'Manage sites, servers, tokens and alerts, and invite deployers and viewers.',
    deployer: 'See everything, deploy, roll back and restart processes.',
    viewer: 'See sites, servers and deploys, and change nothing.',
};

const rank: Record<TeamRole, number> = { viewer: 0, deployer: 1, admin: 2, owner: 3 };

export function isLower(role: TeamRole, than: TeamRole): boolean {
    return rank[role] < rank[than];
}

/** "an admin", "a viewer". */
export function aRole(role: TeamRole): string {
    return `${role === 'owner' || role === 'admin' ? 'an' : 'a'} ${role}`;
}
