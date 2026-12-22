import type { Tone } from '@/lib/status';
import type { IncidentState, PublicState } from '@/types/models';

export const publicTone: Record<PublicState, Tone> = {
    operational: 'ok',
    degraded: 'warn',
    down: 'bad',
    no_data: 'neutral',
};

export const publicLabel: Record<PublicState, string> = {
    operational: 'Operational',
    degraded: 'Degraded',
    down: 'Down',
    no_data: 'No data',
};

export const incidentLabel: Record<IncidentState | 'ongoing', string> = {
    ongoing: 'Ongoing',
    investigating: 'Investigating',
    identified: 'Identified',
    monitoring: 'Monitoring',
    resolved: 'Resolved',
};
