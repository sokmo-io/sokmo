import { describe, expect, it } from 'vitest';

import { deploymentLook } from './status';

describe('deploymentLook', () => {
    it('says a rollback to a failing release leaves the site down', () => {
        expect(deploymentLook({ status: 'rolled_back', restored_healthy: false })).toMatchObject({
            label: 'Rolled back · still down',
            tone: 'bad',
        });
    });

    it('calls a stopped build stopped, not failed', () => {
        expect(deploymentLook({ status: 'failed', build_stopped: true })).toMatchObject({
            label: 'Stopped',
            tone: 'neutral',
        });
    });

    it('keeps the usual look otherwise', () => {
        expect(deploymentLook({ status: 'rolled_back', restored_healthy: true }).label).toBe('Rolled back');
        expect(deploymentLook({ status: 'succeeded' }).label).toBe('Shipped');
    });
});
