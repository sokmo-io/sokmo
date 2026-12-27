import type { ServerDetail } from '@/types/models';

import { formatServerSize } from './format';
import type { IconName } from './status';

/** How the hint about another host key starts. */
export const HOST_CHANGED = 'The SSH host key changed.';

export interface CheckGroup {
    key: string;
    icon: IconName;
    name: string;
    state: 'pending' | 'ok' | 'failed';
    /** What Sokmo needs, and once the server answered what it has, or what is wrong. */
    value: string;
}

/** Checks that show only when they fail, by the name of their row. */
const others: Record<string, { icon: IconName; name: string; value: string }> = {
    'Sokmo agent for this web server': { icon: 'agent', name: 'Agent', value: 'Not for this web server yet' },
    'Not in Sokmo yet': { icon: 'server', name: 'Server', value: 'In Sokmo already' },
    'Room for Sokmo': { icon: 'terminal', name: 'Programs', value: 'Another program is in the way' },
    'Programs on this server': { icon: 'terminal', name: 'Programs', value: 'Could not be checked' },
};

/** The checks of the server's report, under the five things a person knows. */
const groups: Array<{ key: string; icon: IconName; name: string; needs: string; checks: string[] }> = [
    {
        key: 'system',
        icon: 'cpu',
        name: 'System',
        needs: 'Ubuntu 24.04 or 26.04',
        checks: ['Ubuntu 24.04 or 26.04', 'x86-64 processor', 'systemd', 'Virtual or physical server'],
    },
    { key: 'memory', icon: 'memory', name: 'Memory', needs: '1 GB or more', checks: ['Memory'] },
    { key: 'storage', icon: 'disk', name: 'Storage', needs: '2 GB free', checks: ['Disk space'] },
    {
        key: 'network',
        icon: 'network',
        name: 'Network',
        needs: 'A public address',
        checks: ['Panel reachable', 'Public IP', 'Ubuntu mirrors'],
    },
    {
        key: 'ssh',
        icon: 'ssh-key',
        name: 'SSH',
        needs: 'Root login with a key',
        checks: ['OpenSSH port', 'SSH host key', 'Root key login', 'Panel SSH key', 'Host key matches'],
    },
];

/** What is wrong, in fewer words than the hint that says what to do. */
const wrong: Record<string, string> = {
    systemd: 'No systemd',
    'x86-64 processor': 'Not x86-64',
    'Virtual or physical server': 'A container',
    'Disk space': 'Under 2 GB free',
    'Panel reachable': 'Can’t reach the panel',
    'Public IP': 'No public address',
    'Ubuntu mirrors': 'Can’t reach the Ubuntu mirrors',
    'OpenSSH port': 'Not running',
    'SSH host key': 'No host key',
    'Root key login': 'No root login',
    'Panel SSH key': 'Couldn’t add the key',
    'Host key matches': 'Another host key',
};

/** What a server has to tell about itself. */
type Checked = Pick<ServerDetail, 'connection' | 'size_label' | 'ip_address' | 'ssh_port'> & {
    os_version?: string | null;
};

export function checkGroups(server: Checked): CheckGroup[] {
    const { checks = [], failures = [], confirmation } = server.connection ?? {};
    // Until somebody confirms the report, the server still has the port that every new one starts with.
    const port = confirmation ? confirmation.port : server.ssh_port;
    // "3.8 GB · 2 vCPU · 85 GB"
    const measured = formatServerSize(server.size_label).split(' · ');
    const [memory, , disk] = measured.length === 3 ? measured : [];
    const runs = failures.map((hint) => /this server runs (.+?)\.(?: |$)/i.exec(hint)?.[1]).find(Boolean);
    const has: Record<string, string | undefined> = {
        system: server.os_version ? `Ubuntu ${server.os_version}` : undefined,
        memory,
        storage: disk,
        // One that nobody confirmed yet is not the server's.
        network: confirmation ? 'Address to confirm' : server.ip_address === '0.0.0.0' ? undefined : server.ip_address,
        ssh: port ? `Port ${port}` : undefined,
    };
    const known = new Set(groups.flatMap((group) => group.checks));

    return [
        ...groups.map(({ checks: mine, needs, ...group }) => {
            const found = checks.filter(([label]) => mine.includes(label));
            const failed = found.filter(([, state]) => state === 'failed').map(([label]) => label);
            if (found.length === 0) return { ...group, state: 'pending' as const, value: needs };
            if (failed.length === 0) return { ...group, state: 'ok' as const, value: has[group.key] ?? 'Fine' };
            const values = failed.map((label) =>
                label === 'Memory'
                    ? (memory ?? 'Under 1 GB')
                    : label.startsWith('Ubuntu 2')
                      ? (runs ?? 'Not a supported Ubuntu')
                      : wrong[label],
            );
            return { ...group, state: 'failed' as const, value: values.join(', ') };
        }),
        // One that a newer panel adds, or that only some servers have.
        ...checks
            .filter(([label, state]) => !known.has(label) && state === 'failed')
            .map(([label]) => ({
                key: label,
                state: 'failed' as const,
                ...(others[label] ?? { icon: 'agent' as const, name: 'Agent', value: label }),
            })),
    ];
}
