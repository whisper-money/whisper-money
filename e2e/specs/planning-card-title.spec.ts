import {
    config,
    createBudget,
    createCategory,
    expect,
    forCategories,
    iPhone14Pro,
    loginAs,
    planning,
    type Row,
    see,
    test,
} from '../support';

/**
 * The Planning card's title shares its header row with a badge. On a phone the
 * title has to take every pixel up to that badge, and only a name that really
 * does not fit may truncate, without ever widening the card.
 */
test.beforeEach(async () => {
    await config({ 'subscriptions.enabled': false });
});

test.describe(() => {
    test.use(iPhone14Pro);

    test('only truncates a planning card title that does not fit on a phone', async ({
        page,
    }) => {
        const user = await planning.user();
        const category = await createCategory({
            user_id: user.id,
            name: 'Dining',
        });
        const longName = 'Restaurantes'.repeat(8);

        await createBudget(
            { user_id: user.id, name: 'Restaurantes' },
            'monthly',
            forCategories(category),
        );
        await createBudget(
            { user_id: user.id, name: longName },
            'monthly',
            forCategories(category),
        );

        await loginAs(page, user);

        await page.goto('/budgets');

        await see(page, 'Restaurantes');

        const titles = await page.evaluate<Row>(`    (() => {
        const main = document.querySelector('[data-slot="sidebar-inset"]');

        return {
            pageOverflow: main.scrollWidth - main.clientWidth,
            titles: [...document.querySelectorAll('[data-slot="card-title"] a')].map((link) => {
                const card = link.closest('[data-slot="card"]').getBoundingClientRect();
                const column = link.closest('[data-slot="card-title"]').parentElement;
                const badge = column.nextElementSibling.getBoundingClientRect();

                return {
                    name: link.textContent,
                    truncated: link.scrollWidth > link.clientWidth,
                    gapToBadge: badge.left - column.getBoundingClientRect().right,
                    withinCard: link.getBoundingClientRect().right <= card.right,
                };
            }),
        };
    })()`);

        const short = titles.titles.find(
            (title: Row) => title.name === 'Restaurantes',
        );
        const long = titles.titles.find(
            (title: Row) => title.name === longName,
        );

        // Both title columns run up to the badge, only the row's gap-2 apart, so the
        // room a title gets never depends on how wide its own text measures.
        expect(short.truncated).toBe(false);
        expect(Math.abs(short.gapToBadge - 8)).toBeLessThanOrEqual(0.5);
        expect(long.truncated).toBe(true);
        expect(long.withinCard).toBe(true);
        expect(Math.abs(long.gapToBadge - 8)).toBeLessThanOrEqual(0.5);
        expect(titles.pageOverflow).toBeLessThanOrEqual(0);
    });
});
