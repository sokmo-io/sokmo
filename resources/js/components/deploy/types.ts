import type { DeploymentStep, LogKind, LogLine, Timestamp } from '@/types/models';

/*
 * The deploy page's newer props. Every added field is optional, so the page
 * still reads an older backend. Once resources/js/types/models.ts carries
 * these fields, these types can become plain aliases of it.
 */

export interface DeployStep extends DeploymentStep {
    started_at?: Timestamp | null;
    finished_at?: Timestamp | null;
    /** The median of this step's last 10 successful runs; null with fewer than 3. */
    typical_duration_ms?: number | null;
}

export interface DeployLogLine extends LogLine {
    /** The line's number in the whole log, from 1. */
    n?: number;
    /** The engine key of the step that wrote it. */
    step_key?: string | null;
    level?: LogKind;
}

/** One shape for the viewer: `kind` taken from `level` when the backend sends it. */
export function normaliseLog(log: DeployLogLine[]): DeployLogLine[] {
    return log.map((line) => (line.level && line.level !== line.kind ? { ...line, kind: line.level } : line));
}
