import type { ChecklistItem } from '@/components/Steps';
import type { ProvisionStep, ServerDetail } from '@/types/models';

import { isHostKeyMismatch } from './hostKey';
import { provisionLabels } from './status';

/** The one thing to do before a server can be set up. It has the page for itself. */
export type SetupScreen = 'droplet' | 'connect' | 'seen-address' | 'confirm-address' | 'found' | 'access';

/** The setup stopped because no owner could be sure to get in without a password. */
export const isAccessBlocked = ({ status, provision_error }: ServerDetail) =>
    status === 'failed' && Boolean(provision_error?.includes('Setup stopped before changing SSH passwords'));

/** `byHand`: somebody uses the install command for a droplet that did not connect on its own. */
export function setupScreen(server: ServerDetail, byHand: boolean): SetupScreen | null {
    const { connection } = server;
    if (isAccessBlocked(server)) return 'access';
    if (server.status !== 'waiting') return null;
    if (server.droplet && !connection?.reported && !byHand) return 'droplet';
    if (connection && (!connection.reported || connection.failures.length > 0)) return 'connect';
    if (connection?.confirmation) return connection.confirmation.own ? 'seen-address' : 'confirm-address';
    if (server.found?.asks) return 'found';
    return connection ? 'access' : null;
}

/** It came through "Connect your server", and its setup keeps the picture and the steps of that page. */
export const keepsConnectSteps = ({ status, connection }: ServerDetail) =>
    (status === 'provisioning' || status === 'failed') && Boolean(connection?.reported);

/** Why a setup stopped: another host key, no answer over SSH, a restart that did not end, or a step. */
export type SetupStop = 'identity' | 'unreachable' | 'restart' | 'step';

const noAnswer =
    /timed out|connection refused|no route to host|network is unreachable|connect to host|connection reset/i;

export function setupStop(server: ServerDetail, steps: ProvisionStep[]): SetupStop | null {
    if (server.status !== 'failed') return null;
    if (isHostKeyMismatch(server.provision_error)) return 'identity';
    if (server.provision_step === 0 && noAnswer.test(server.provision_error ?? '')) return 'unreachable';
    return steps.some((step) => step.restarts && step.status === 'failed') ? 'restart' : 'step';
}

export function connectionChecks(server: ServerDetail): ChecklistItem[] {
    return (server.connection?.checks ?? []).map(([label, state]) => ({ key: label, label, state, check: true }));
}

/** What a step that restarts the server says under its name. */
const restartDetail: Partial<Record<ProvisionStep['status'], string>> = {
    running: 'Restarts once to use the updates',
    ok: 'Restarted once to use the updates',
    failed: 'The restart did not finish',
};

export function setupChecklist(steps: ProvisionStep[], waiting: boolean): ChecklistItem[] {
    if (steps.length === 0) {
        return provisionLabels.map((label, index) => ({ key: index, label, state: 'pending' }));
    }
    return [...steps]
        .sort((a, b) => a.position - b.position)
        .map((step) => ({
            key: step.position,
            label: step.label,
            detail:
                step.status === 'skipped'
                    ? 'Skipped · not needed for this role'
                    : step.restarts && !waiting
                      ? restartDetail[step.status]
                      : undefined,
            // Before the first run nothing is running yet, whatever the placeholder rows say.
            state: waiting && step.status === 'running' ? 'pending' : step.status,
            started_at: step.started_at,
            duration_ms: step.duration_ms,
            output: step.output,
        }));
}

/** How many of the steps are behind, up to the first that is not. */
export function stepsDone(items: ChecklistItem[]): number {
    const unfinished = items.findIndex((item) => item.state !== 'ok' && item.state !== 'skipped');
    return unfinished === -1 ? items.length : unfinished;
}

/** A one-liner to paste in a root shell on the new server. */
export function authorizeCommand(key: string): string {
    const quoted = `'${key.trim().replace(/'/g, `'\\''`)}'`;
    return `mkdir -p /root/.ssh && chmod 700 /root/.ssh && touch /root/.ssh/authorized_keys && chmod 600 /root/.ssh/authorized_keys && (grep -Fqx ${quoted} /root/.ssh/authorized_keys || printf '\\n%s\\n' ${quoted} >> /root/.ssh/authorized_keys)`;
}
