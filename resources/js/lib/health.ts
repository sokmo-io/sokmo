import { formatClock, shortSha } from './format';
import type { DeploymentRow, HealthCheck } from '@/types/models';

export const medianTip = 'Median: half of checks answered faster than this';
export const medianUpTip = "Median response time of each site's /up health check";
export const p95Tip = '95% of checks answered faster than this';

// Match the health monitor and daily uptime calculation.
export function passed(check: Pick<HealthCheck, 'status_code'>) {
    return check.status_code === 200;
}

/** The value at `share` (0 to 1) of an ascending list, between two of them when it falls there. */
export function quantile(sorted: number[], share: number): number {
    if (sorted.length === 0) return NaN;
    const at = (sorted.length - 1) * share;
    const [low, high] = [sorted[Math.floor(at)], sorted[Math.ceil(at)]];
    return low + (high - low) * (at % 1);
}

export function median(values: number[]): number | null {
    return values.length
        ? quantile(
              [...values].sort((a, b) => a - b),
              0.5,
          )
        : null;
}

export type ChartCheck = HealthCheck & { deploy?: string };

// Mark the first observation after each deploy request, including multiple deploys between checks.
export function markDeploys(
    pulse: HealthCheck[],
    deployments: Pick<DeploymentRow, 'sha' | 'created_at'>[],
): ChartCheck[] {
    const checks: ChartCheck[] = pulse.map((check) => ({ ...check }));
    if (!checks.length) return checks;
    for (const deployment of deployments) {
        const at = Date.parse(deployment.created_at);
        if (at < Date.parse(checks[0].checked_at)) continue;
        const next = checks.find((check) => Date.parse(check.checked_at) >= at);
        if (next)
            next.deploy = [next.deploy, `Deploy ${shortSha(deployment.sha)} · ${formatClock(deployment.created_at)}`]
                .filter(Boolean)
                .join(', ');
    }
    return checks;
}
