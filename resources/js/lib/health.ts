import { formatClock, shortSha } from './format';
import type { DeploymentRow, HealthCheck } from '@/types/models';

// Match the health monitor and daily uptime calculation.
export function passed(check: Pick<HealthCheck, 'status_code'>) {
    return check.status_code === 200;
}

/** Checks run every minute. After this many seconds without one, nobody knows how a site is. As in incidents.rs. */
export const SILENT_AFTER = 5 * 60;

/** A day with less uptime than this, in percent, is not green. As in status_report.rs. */
export const GREEN_DAY = 99.9;

const HOUR = 3_600_000;

/** The checks of the hour before `at`: the one choice for the figures, the bars and the table. */
export const inLastHour = (pulse: HealthCheck[], at: string) =>
    pulse.filter((check) => Date.parse(check.checked_at) >= Date.parse(at) - HOUR);

/** What a check got, as a sentence. Nothing for a good answer. */
export function answered(code: number | null | undefined): string | undefined {
    if (code === null || code === undefined || code === 200) return undefined;
    if (code === 0) return 'It does not answer';
    return code >= 400 ? `It answers with error ${code}` : `It answers with ${code} instead of 200`;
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
