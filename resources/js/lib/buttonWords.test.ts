import { expect, it } from 'vite-plus/test';

// A button says what it does and nothing more. While it works, its spinner shows that.
it('puts no dots behind the words of a button', () => {
    const sources = import.meta.glob<string>('../**/*.tsx', { query: '?raw', import: 'default', eager: true });
    const dots = [
        /(?:loadingText|busyLabel)=(?:"[^"]*…|\{[^{}]*…)/,
        /<(Button|FixButton|RestartButton|MenuItem)\b(?:[^<>]|=>)*>\s*[^<>{}]*…\s*<\/\1>/,
    ];
    const strays = Object.entries(sources)
        .filter(([file, source]) => !file.endsWith('.test.tsx') && dots.some((dot) => dot.test(source)))
        .map(([file]) => file);
    expect(Object.keys(sources).length).toBeGreaterThan(100);
    expect(strays).toEqual([]);
});
