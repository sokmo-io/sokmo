import type { SavedRole, TeamRole } from '@/types/shared';

/** What each role may do, in one line. */
export const roles: Record<TeamRole, string> = {
    owner: 'Everything an admin can do, and manage owners, admins, SSH host keys and root SSH keys.',
    admin: 'Manage sites, servers, tokens and alerts, and invite deployers and viewers.',
    deployer: 'See everything, deploy, roll back and restart processes.',
    viewer: 'See sites, servers and deploys, and change nothing.',
};

const rank: Record<SavedRole, number> = { unknown: -1, viewer: 0, deployer: 1, admin: 2, owner: 3 };

export function isLower(role: SavedRole, than: SavedRole): boolean {
    return rank[role] < rank[than];
}

/** "an admin", "a viewer". */
export function aRole(role: SavedRole): string {
    return `${role === 'owner' || role === 'admin' ? 'an' : 'a'} ${role}`;
}
