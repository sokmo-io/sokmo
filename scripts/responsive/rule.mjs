/*
 * One look on every page (sokmo#970): the values that `check.mjs --look` lets pass, and the few places that may
 * differ. A page that leaves the rule fails the check. The shared components have these values already, see
 * docs/responsive.md, so a new page that uses them passes without a thought.
 */
const one =
    (...values) =>
    (value) =>
        values.includes(value);
const about =
    (wanted, by = 1) =>
    (value) =>
        Math.abs(Number(value) - wanted) <= by;
/** The size at the end of "StatusMark failed 12 px". */
const pixels = (value) => parseFloat(value.match(/[\d.]+(?= px$)/)?.[0]);

export const rules = [
    { fact: /^(dialog )?card corner$/, fits: one('8px'), wanted: '8 px (`Card`, in a dialog `rounded-lg`)' },
    // More than 30 px is another part of the page, not a gap.
    { fact: /^gap between cards$/, fits: (value) => about(14)(value) || value > 30, wanted: '14 px (`gap-3.5`)' },
    { fact: /^card: margin$/, fits: about(16), wanted: '16 px (`CardHeader` and `CardBody`)' },
    // A button further in does not stand at the edge.
    { fact: /^card: right margin of buttons$/, fits: (value) => about(16)(value) || value > 20, wanted: '16 px' },
    { fact: /^card head: letters$/, fits: one('13px / 600', '14px / 500'), wanted: '`CardHeader` or `AnswerHead`' },
    { fact: /^card name: component$/, fits: one('CardHeader'), wanted: '`CardHeader`' },
    { fact: /^card name: icon$/, fits: one('16 px'), wanted: 'an icon of 16 px, from `CardHeader`' },
    {
        fact: /^tile: size and corner$/,
        fits: one('44 px, 11 px', '36 px, 8 px', '28 px, 6 px'),
        wanted: '44/11, 36/8 or 28/6 px (`tile` and `IconTile`)',
    },
    { fact: /^icon: size$/, fits: (value) => [12, 14, 16, 18, 20, 24].includes(parseFloat(value)), wanted: '12 to 24' },
    { fact: /^icon: line$/, fits: (value) => value.startsWith('1.5 '), wanted: '1.5' },
    { fact: /^icon: drawn in place$/, fits: () => false, wanted: 'a glyph of components/icons, through `Icon`' },
    {
        fact: /^mark for failed$/,
        // A cross needs 12 px. The dense grids have a diamond.
        fits: (value) =>
            /^(NightMark failed|StateShape down) /.test(value) ||
            (/^(StepIcon failed|StatusMark failed|X|CircleX) /.test(value) && pixels(value) >= 12),
        wanted: 'a cross of 12 px or more (`StatusMark`, `StepIcon`, `StateMark`)',
    },
    {
        fact: /^mark for good$/,
        fits: (value) => /^(\w+ (done|up|saved|tested)|Check|CircleCheck) /.test(value),
        wanted: 'a check or a dot',
    },
    {
        fact: /^mark for busy$/,
        fits: (value) => /^(\w+ (running|deploying)|Spinner) /.test(value),
        wanted: 'a ring, half filled',
    },
    {
        fact: /^mark for waiting$/,
        fits: (value) => /^(\w+ (waiting|due|idle|unchecked|unknown)|Ring) /.test(value),
        wanted: 'an empty ring',
    },
    {
        fact: /^mark for skipped$/,
        fits: (value) => /^(\w+ (dash|missed|skipped)|Minus) /.test(value),
        wanted: 'a dash',
    },
    { fact: /^label: first letter$/, fits: one('large'), wanted: 'a large letter (`StatusPill`)' },
    // The first rule that fits a fact counts, so this one stands before the general one.
    { fact: /^button in a dialog foot: height$/, fits: one('32'), view: '1440', wanted: '32 px' },
    { fact: /^button in a [a-z ]+: height$/, fits: one('26', '32'), view: '1440', wanted: '26 or 32 px (`Button`)' },
    { fact: /^icon button in a row$/, fits: one('28 x 26'), view: '1440', wanted: '28 x 26 px' },
    { fact: /^choices: last row$/, fits: one('full'), wanted: 'no choice alone in the last row' },
    {
        fact: /^dialog: width$/,
        fits: one('440', '560', '840'),
        view: '1440',
        wanted: '`size` of `Dialog`: 440, 560 or 840',
    },
    { fact: /^dialog: corner$/, fits: one('8px'), view: '1440', wanted: '8 px' },
    { fact: /^dialog title: letters$/, fits: one('14px / 500'), view: '1440', wanted: '`Dialog`' },
    // A long name takes a smaller size.
    { fact: /^page title: letters$/, fits: one('21px / 600', '19px / 600', '17px / 600'), wanted: '`PageHeader`' },
];

/**
 * What may differ, and why. Keep it short: first ask whether the page can use the shared component.
 * `in` names the component, `page` the page of the check.
 */
export const exceptions = [
    {
        why: 'A step on a line stands in a ring, so that the line ends at it.',
        fact: /^tile: size/,
        value: /round$/,
        in: [
            'BuildTrack',
            'ConnectSteps',
            'StepTimeline',
            'WhereItStopsCard',
            'ReleaseTrack',
            'Steps',
            'StepsFoot',
            'Cut',
        ],
    },
    {
        why: 'The things in a picture of servers or places are drawn larger than a tile in a row.',
        fact: /^tile: size/,
        in: ['ConnectPicture', 'ServerPlan', 'NoCopies', 'FirstCopyCard', 'FirstCopyFailed', 'NowAndAfter'],
    },
    {
        why: 'The logo of an app, an extension or a team has room for its own shape: 40 px, corner 8.',
        fact: /^tile: size/,
        value: /^40 px, 8 px$/,
        in: ['MarkTile', 'AppTile', 'LogoField'],
    },
    { why: 'A colour to choose is a round swatch.', fact: /^(tile: size|card: margin)/, in: ['Accents'] },
    {
        why: 'A line of a log starts further left, to be long.',
        fact: /^card: margin$/,
        in: ['LogViewer', 'OutputLines'],
    },
    { why: 'The table of keys fills its card, and its cells have the margin.', fact: /^card: margin$/, in: ['Cell'] },
    {
        why: 'The pages before the sign-in have one card in the middle, with more room.',
        fact: /^card: margin$/,
        in: ['AuthFrame'],
    },
    {
        why: 'What stands in the middle of an empty card has no margin of its own.',
        fact: /^card: margin$/,
        in: ['EmptyState', 'EmptyArt', 'NoCopies', 'ConnectPicture'],
    },
    { why: 'The first line is a label of the form beside it.', fact: /^card (head|name): /, in: ['OwnPairOrder'] },
    {
        why: 'Logos are not equally wide, and stand in the middle of their place.',
        fact: /^card: margin$/,
        in: ['BrandMark', 'PartMark'],
    },
    {
        why: 'Finger room around a short word that sorts a table.',
        fact: /^card: margin$/,
        value: /^14$/,
        in: ['DataTable'],
    },
    { why: 'The die rolls, so its dots are a picture of its own.', fact: /^icon: drawn in place$/, in: ['Die'] },
    {
        why: 'The last line of a list opens the rest of it.',
        fact: /^button in a dialog foot: height$/,
        in: ['ShortList'],
    },
    { why: 'The small picture of a theme.', fact: /^card corner$/, in: ['Painted'] },
    { why: 'The day above its entries.', fact: /^card (head|name): /, in: ['DayHeading'] },
    { why: 'A project in the list of projects is its name.', fact: /^card (head|name): /, in: ['PhoneProjects'] },
    { why: 'The whole head opens the list of checks (`details`).', fact: /^card name: /, in: ['ChecksCard'] },
    { why: 'The small mark beside the name of a page in a menu.', fact: /^mark for failed$/, in: ['PartPicker'] },
    { why: 'On, Watch and Off are choices with their own picture.', fact: /^mark for /, in: ['Modes'] },
    {
        why: 'Servers of one pair stand closer together, or with the line between them.',
        fact: /^gap /,
        in: ['Several'],
    },
    {
        why: 'A box with one command, with chips or with a number and its unit looks like a field.',
        fact: /^dialog card corner$/,
        value: /^6px$/,
        in: ['CommandBox', 'MissingAddress', 'ChipsField', 'Amount'],
    },
    {
        why: 'The events are boxes to tick, as many as there are.',
        fact: /^(card: margin|dialog card: margin|choices: last row)$/,
        in: ['EventPicker'],
    },
    { why: 'The search of the panel is a list, not a question.', fact: /^dialog: width$/, in: ['CommandPalette'] },
    {
        why: 'Extensions stand in columns to compare.',
        fact: /^dialog: width$/,
        value: /^960$/,
        in: ['ExtensionPicker'],
    },
    { why: 'These pages show a theme with rounder corners.', fact: /corner$/, page: /^appearance-(full|surprise)$/ },
];

const excused = (row) =>
    exceptions.some(
        (other) =>
            other.fact.test(row.fact) &&
            (!other.in || other.in.some((name) => row.owners.includes(name))) &&
            (!other.page || other.page.test(row.page)) &&
            (!other.value || other.value.test(row.value)),
    );

/** The places that leave the rule, one line for each fact, value and component. */
export function broken(facts, nameOf = (owners) => owners[0] ?? 'page') {
    const found = new Map();
    for (const row of facts) {
        const rule = rules.find(({ fact, view }) => fact.test(row.fact) && (!view || view === row.view));
        if (!rule || rule.fits(row.value) || excused(row)) continue;
        const component = nameOf(row.owners);
        const key = `${row.fact}|${row.value}|${component}`;
        const line = found.get(key) ?? {
            fact: row.fact,
            value: row.value,
            wanted: rule.wanted,
            component,
            example: row.example,
            owners: row.owners.slice(0, 8),
            pages: new Set(),
        };
        line.pages.add(`${row.page}${row.state ? ` › ${row.state}` : ''} at ${row.view}`);
        found.set(key, line);
    }
    return [...found.values()]
        .map((line) => ({ ...line, pages: [...line.pages] }))
        .sort((a, b) => b.pages.length - a.pages.length);
}
