import { describe, expect, it } from 'vitest';

import { stepsInOneLine } from '@/components/deploy/DeploySteps';
import { releaseLook } from '@/components/Release';
import type { DeploymentStep } from '@/types/models';

import { byWhom, deploymentLook, underWay } from './status';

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

describe('a name that only a newer panel knows', () => {
    const steps = [
        { position: 1, key: 'download', label: 'Download', status: 'ok' },
        { position: 2, key: 'migrate', label: 'Run migrations', status: 'unknown' },
    ] as DeploymentStep[];

    it('is neither a success nor a failure', () => {
        expect(deploymentLook({ status: 'unknown' })).toMatchObject({ label: 'Unknown', tone: 'neutral' });
        expect(releaseLook({ status: 'unknown' }, true)).toMatchObject({ state: 'queued', word: 'Unknown' });
        expect(byWhom('unknown', 'Ada')).toBe('Ada');
    });

    it('is under way until it has ended', () => {
        expect(underWay({ status: 'unknown' })).toBe(true);
        expect(underWay({ status: 'unknown', finished_at: '2026-12-25T10:00:00Z' })).toBe(false);
        expect(underWay({ status: 'failed' })).toBe(false);
    });

    it('leaves a step unfinished', () => {
        expect(stepsInOneLine(steps)).toEqual({ state: 'unknown', text: 'Migrate: unknown' });
    });
});
