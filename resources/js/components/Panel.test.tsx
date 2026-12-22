import { markDeploys, passed } from '@/lib/health';
import { renderToStaticMarkup as render } from 'react-dom/server';
import { expect, it, vi } from 'vite-plus/test';

import { useReducedMotion } from '@/hooks/useReducedMotion';
import type { DeploymentStep } from '@/types/models';
import { EmptyState, EmptyStateAction } from './EmptyState';
import { StepChecklist, type ChecklistItem } from './Steps';
import { Bars, LineChart } from './charts';
import { scrubIndex } from './charts/Scrub';
import { StepTimeline } from './deploy/StepTimeline';

vi.mock('@inertiajs/react', () => ({ Link: 'a' }));
vi.mock('@/hooks/useReducedMotion', () => ({ useReducedMotion: vi.fn(() => false) }));

it('renders the actual pipeline in order and links only started or skipped steps to the deploy log', () => {
    const steps: DeploymentStep[] = [
        { position: 1, key: 'download', label: 'Download build', status: 'ok', duration_ms: 2100 },
        { position: 2, key: 'link_shared', label: 'Link shared', status: 'skipped' },
        { position: 3, key: 'migrate', label: 'Run migrations', status: 'running' },
        { position: 4, key: 'switch', label: 'Switch release', status: 'pending' },
    ];
    const html = render(<StepTimeline steps={steps} deploymentId="abc" />);
    expect(html).toMatch(
        /#step-1.*?>Download<.*?2.1.*?done.*?#step-2.*?>Link<.*?skipped.*?#step-3.*?step-running.*?>Migrate<.*?running.*?>Switch<.*?not started/s,
    );
    expect(html).not.toContain('#step-4');
    expect(html).not.toContain('Rollback');
});

it('distinguishes the failed health check from a successful rollback', () => {
    const html = render(
        <StepTimeline
            steps={[
                { position: 7, key: 'health_check', label: 'Check /up', status: 'failed', duration_ms: 400 },
                { position: 8, key: 'rollback', label: 'Roll back', status: 'ok', duration_ms: 1300 },
            ]}
            hasLog={(position) => position === 7}
            onSelect={vi.fn()}
        />,
    );
    expect(html.match(/<button/g)).toHaveLength(1);
    expect(html).toMatch(/Health check.*?failed.*?Rollback.*?rolled back/s);
});

it('stages only newly received checks within 600 ms and shows them immediately under reduced motion', () => {
    const items: ChecklistItem[] = [
        { key: 'os', label: 'Ubuntu', state: 'ok' },
        { key: 'disk', label: 'Disk', state: 'ok' },
        { key: 'ssh', label: 'SSH', state: 'ok' },
        { key: 1, label: 'Firewall', state: 'failed', output: 'Provisioning stopped' },
    ];
    const view = () => render(<StepChecklist items={items} reveal={3} waterfall />);
    const animated = view();
    expect(animated.match(/animation-delay:\d+ms/g)).toEqual([
        'animation-delay:0ms',
        'animation-delay:225ms',
        'animation-delay:450ms',
    ]);
    expect(animated).toMatch(/SSH.*?Firewall.*?<details open.*?Provisioning stopped/s);
    vi.mocked(useReducedMotion).mockReturnValueOnce(true);
    const reduced = view();
    expect(reduced).not.toMatch(/animation-delay|animate-fade-in/);
    expect(reduced).toMatch(/Ubuntu.*?Disk.*?SSH.*?Firewall/s);
});

it('scrubs in both directions, clamps at endpoints and dismisses the readout', () => {
    expect(scrubIndex('ArrowLeft', 2, 3)).toBe(1);
    expect(scrubIndex('ArrowRight', 1, 3)).toBe(2);
    expect(scrubIndex('ArrowLeft', 0, 3)).toBe(0);
    expect(scrubIndex('ArrowRight', 2, 3)).toBe(2);
    expect(scrubIndex('Home', 2, 3)).toBe(0);
    expect(scrubIndex('End', 0, 3)).toBe(2);
    expect(scrubIndex('Escape', 0, 3)).toBeNull();
    expect(scrubIndex('Tab', 0, 3)).toBeUndefined();
});

it('exposes the initial keyboard reading, including gaps, deploy SHA and failed counts', () => {
    const line = render(
        <LineChart
            label="Latency"
            points={[{ v: 30 }, { t: '13:00', v: null, status: 'No answer', deploy: 'Deploy b123456' }]}
        />,
    );
    expect(line).toContain('role="slider"');
    expect(line).toContain('aria-valuenow="2"');
    expect(line).toContain('aria-valuetext="13:00, no reading, No answer, Deploy b123456"');
    const bars = render(
        <Bars label="Deploys" data={[{ label: 'Dec 20', parts: [{ tone: 'bad', name: 'failed', value: 0 }] }]} />,
    );
    expect(bars).toContain('aria-valuetext="Dec 20, failed 0"');
});

it.each([
    'servers',
    'sites',
    'deploys',
    'keys',
    'agents',
    'notifications',
    'search',
    'diary',
    'environment',
    'metrics',
    'not-found',
    'server-error',
] as const)('renders %s with a decorative drawing and one normal button', (art) => {
    const html = render(
        <EmptyState art={art} title="Empty" action={<EmptyStateAction>Continue</EmptyStateAction>}>
            Nothing here.
        </EmptyState>,
    );
    const svg = html.match(/<svg.*?<\/svg>/s)?.[0] ?? '';
    expect(svg).toContain('viewBox="0 0 120 48"');
    expect(svg).toContain('width="120" height="48"');
    expect(svg).toContain('fill="none" stroke="currentColor" stroke-width="1.5"');
    expect(svg).toContain('stroke-linecap="round" stroke-linejoin="round"');
    expect(svg).toContain('aria-hidden="true"');
    expect(svg).toContain('text-fg-muted');
    expect(svg.match(/stroke-accent-fg/g)).toHaveLength(1);
    expect(svg).not.toMatch(/<text|Gradient|animate-|fill="(?!none")/);
    expect(html).toMatch(/<\/svg>.*?Empty.*?Nothing here.*?<button.*?Continue/s);
    // Not a link: the next step has to look like something to press.
    expect(html).not.toMatch(/<button[^>]*(bg-transparent|underline)/);
    expect(html.match(/<button/g)).toHaveLength(1);
});

it('counts only HTTP 200 and groups deploys at the first check after each request', () => {
    const pulse = [
        { checked_at: '2026-01-01T00:00:00Z', status_code: 200 },
        { checked_at: '2026-01-01T00:01:00Z', status_code: 302 },
    ];
    expect(pulse.filter(passed)).toEqual([pulse[0]]);
    const checks = markDeploys(pulse, [
        { created_at: '2025-12-31T23:59:00Z', sha: 'old' },
        { created_at: '2026-01-01T00:00:10Z', sha: 'abc1234567' },
        { created_at: '2026-01-01T00:01:00Z', sha: 'def56789' },
        { created_at: '2026-01-01T00:02:00Z', sha: 'future' },
    ]);
    expect(checks[0].deploy).toBeUndefined();
    expect(checks[1].deploy).toMatch(/abc1234 .*def5678 /);
    expect(checks[1].deploy).not.toMatch(/old|future/);
});
