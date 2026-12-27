import { createUser, expect, loginAs, type Row, see, test } from '../support';

test('caps the app content width on wide screens and keeps the header aligned', async ({
    page,
}) => {
    const user = await createUser({}, 'onboarded');

    await loginAs(page, user);

    await page.goto('/dashboard');
    await see(page, 'Overview of your financial health');

    const measures = await page.evaluate<Row>(`    (() => {
        const content = document.querySelector('[data-testid="page-content"]');
        const headerRow = document.querySelector('[data-testid="page-header"]');

        return {
            available: content.parentElement.getBoundingClientRect().width,
            content: content.getBoundingClientRect().width,
            contentLeft: content.getBoundingClientRect().left,
            headerRowLeft: headerRow.getBoundingClientRect().left,
        };
    })()`);

    // Guard: without room to spare the cap would not kick in and the test would prove nothing.
    expect(measures.available).toBeGreaterThan(1280);
    // 1280px is `--container-page` (80rem), used through the `max-w-page` utility.
    expect(Math.abs(measures.content - 1280)).toBeLessThanOrEqual(1);
    expect(
        Math.abs(measures.headerRowLeft - measures.contentLeft),
    ).toBeLessThanOrEqual(1);
});
