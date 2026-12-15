// The screenshots the public documentation embeds.
//
// Every shot is taken twice, light and dark, because a documentation page shows
// the copy that matches the reader's theme (see DocumentationMarkdown). They are
// always taken in English, whatever language the page embedding them is written
// in, and they are cropped to the component rather than the whole screen.
//
// The data comes from `demo:reset`, so the figures are plausible and the same
// every time instead of whatever happens to be in the local database.
//
// Prerequisites:
//   - `composer run dev` running.
//
// Usage:
//   node scripts/docs-screenshots.mjs                  # all of them
//   node scripts/docs-screenshots.mjs saved-filters    # just these
//   HEADLESS=0 node scripts/docs-screenshots.mjs       # watch it run
//   SKIP_SEED=1 node scripts/docs-screenshots.mjs      # reuse the seeded data

import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import process from 'node:process';
import {
    artisan,
    artisanJson,
    detectBaseUrl,
    EMAIL,
    launchBrowser,
    log,
    login,
    OUT_DIR,
    seedAccount,
    themeCookie,
} from './docs-media.mjs';

const ACCOUNT = 'Primary Checking';
const GOAL_NAME = 'New kitchen';
const CONTRIBUTION = 'Transfer to savings';
// Narrow on purpose: a full-width filter bar shot at 1280 is a thin strip that
// reads as nothing once it is scaled into a 768px column of prose.
const VIEWPORT = { width: 900, height: 1000 };
const SCALE = 2;

const BASE_URL = detectBaseUrl();

/**
 * A screenshot of the preview step is only worth taking if there is a duplicate
 * in it to be flagged, so the import file quotes a transaction the account
 * already holds: the duplicate check matches on account, date, amount and
 * description.
 */
function seededTransaction() {
    return artisanJson([
        'tinker',
        '--execute',
        `$user = App\\Models\\User::where('email', '${EMAIL}')->firstOrFail();
         $transaction = App\\Models\\Transaction::query()
             ->whereBelongsTo($user)
             ->whereHas('account', fn ($account) => $account->where('name', '${ACCOUNT}'))
             ->orderByDesc('transaction_date')
             ->firstOrFail();
         echo json_encode([
             'date' => $transaction->transaction_date->format('Y-m-d'),
             'description' => $transaction->description,
             'amount' => number_format($transaction->amount / 100, 2, '.', ''),
         ]);`,
    ]);
}

/**
 * Splits, savings goals and broker imports are all still behind a feature flag
 * that resolves false, so their screens would be a 404, a missing page and a
 * drawer with no broker step. `demo:reset` seeds no split and no goal either.
 * They are seeded here rather than in app/Services/Demo, which is the public
 * demo account and is governed by its own rules.
 *
 * The goal's contributions are written rather than borrowed from the seeded
 * transactions: six even monthly transfers draw a saving pace, which is the
 * thing the progress screenshot exists to show, and a handful of random
 * expenses would draw a zigzag that teaches nothing.
 */
function seedFeatures() {
    return artisan([
        'tinker',
        '--execute',
        `$user = App\\Models\\User::where('email', '${EMAIL}')->firstOrFail();
         Laravel\\Pennant\\Feature::for($user)->activate(App\\Features\\SplitTransactions::class);
         Laravel\\Pennant\\Feature::for($user)->activate(App\\Features\\SavingsGoals::class);

         // demo:reset clears labels but not goals, so a re-run would otherwise
         // pile up goals whose label no longer exists.
         App\\Models\\SavingsGoal::query()->where('user_id', $user->id)->forceDelete();

         $label = $user->labels()->create([
             'name' => '${GOAL_NAME}',
             'color' => App\\Enums\\LabelColor::Emerald->value,
             'source' => App\\Enums\\LabelSource::SavingsGoal,
         ]);
         $goal = $user->savingsGoals()->create([
             'label_id' => $label->id,
             'name' => '${GOAL_NAME}',
             'target_amount' => 600000,
             'initial_amount' => 120000,
             'target_date' => now()->addMonths(6)->toDateString(),
         ]);
         // Half a year of saving already behind it, so the chart has a line to
         // draw and the projection has a pace to extend.
         $goal->forceFill(['created_at' => now()->subMonths(6)])->save();

         $account = $user->accounts()->where('name', '${ACCOUNT}')->firstOrFail();
         $savings = $user->categories()->where('type', 'savings')->first();

         // Created through the model, events and all: no seeded automation rule
         // matches "transfer", and the category is set here, so nothing re-files
         // these. A rule provider that grows one would break that.
         foreach (range(5, 0) as $month) {
             $account->transactions()->create([
                 'user_id' => $user->id,
                 'category_id' => $savings?->id,
                 'description' => '${CONTRIBUTION}',
                 'description_iv' => null,
                 'transaction_date' => now()->subMonthsNoOverflow($month)->startOfDay(),
                 'amount' => -40000,
                 'currency_code' => $user->currency_code ?? 'USD',
             ])->labels()->attach($label->id);
         }

         // A grocery run, so that splitting it between groceries and a present
         // reads as something somebody would actually do. Split through the
         // service, so the seeded split obeys the invariants a real one does.
         $original = App\\Models\\Transaction::query()
             ->whereBelongsTo($user)
             ->whereBelongsTo($account)
             ->whereNull('split_parent_id')
             ->whereHas('category', fn ($category) => $category->where('name', 'Groceries'))
             ->where('amount', '<', -3000)
             ->orderByDesc('transaction_date')
             ->firstOrFail();
         $share = (int) round($original->amount * 0.7);
         $parts = app(App\\Services\\TransactionSplitter::class)->split($original, [
             ['amount' => $share],
             ['amount' => $original->amount - $share],
         ]);

         // The categories go straight onto the rows afterwards, through the
         // query builder so no model events fire. A demo automation rule
         // matches this merchant and files every new transaction it sees under
         // one category — which is the one thing this screenshot must not show,
         // since the whole point is that each part gets its own.
         $categories = $user->categories()->whereIn('name', ['Groceries', 'Gifts'])->pluck('id', 'name');
         foreach (['Groceries', 'Gifts'] as $index => $name) {
             App\\Models\\Transaction::whereKey($parts[$index]->id)->update([
                 'category_id' => $categories[$name] ?? null,
                 'category_source' => App\\Enums\\CategorySource::Manual->value,
                 'categorized_by_rule_id' => null,
             ]);
         }`,
    ]);
}

/**
 * The goal to shoot and the description the split parts inherited, read back
 * rather than returned by the seed so that SKIP_SEED=1 can reuse what the last
 * run left behind.
 */
function seededFeatures() {
    return artisanJson([
        'tinker',
        '--execute',
        `$user = App\\Models\\User::where('email', '${EMAIL}')->firstOrFail();
         echo json_encode([
             'goal' => App\\Models\\SavingsGoal::query()->where('user_id', $user->id)->where('kind', 'one_off')->value('id'),
             'monthlyGoal' => App\\Models\\SavingsGoal::query()->where('user_id', $user->id)->where('kind', 'monthly')->value('id'),
             'sharedAccount' => $user->accounts()->where('name', '${SHARED_ACCOUNT}')->value('id'),
             'split' => App\\Models\\Transaction::query()
                 ->whereBelongsTo($user)
                 ->whereNotNull('split_parent_id')
                 ->value('description'),
         ]);`,
    ]);
}

const SHARED_ACCOUNT = 'Joint Checking';

/**
 * A share on the joint account and one of its transactions set apart from it, so
 * the list has a row that follows the account (dashed mark) next to one with a
 * share of its own (filled mark). The per-transaction share is behind a flag
 * that resolves false, like splits and goals.
 *
 * Seeded by the two shots that need it and undone after each by
 * clearTransactionShare(): a 50% account changes the dashboard, cashflow and
 * budget figures every other shot shows. Written through the query builder, so
 * no model event re-weighs budgets on the way in or out.
 */
function seedTransactionShare() {
    return artisan([
        'tinker',
        '--execute',
        `$user = App\\Models\\User::where('email', '${EMAIL}')->firstOrFail();
         Laravel\\Pennant\\Feature::for($user)->activate(App\\Features\\TransactionShare::class);

         $account = $user->accounts()->where('name', '${SHARED_ACCOUNT}')->firstOrFail();
         App\\Models\\Account::whereKey($account->id)->update(['ownership_percentage' => 50]);
         App\\Models\\Transaction::query()->whereBelongsTo($account)->update(['ownership_percentage' => null]);

         // The second row in the list's own order, so the one above it still
         // shows the account's share and the two marks sit side by side.
         $rowWithOwnShare = App\\Models\\Transaction::query()
             ->whereBelongsTo($account)
             ->sortedForList()
             ->skip(1)
             ->firstOrFail();
         App\\Models\\Transaction::whereKey($rowWithOwnShare->id)->update(['ownership_percentage' => 25]);`,
    ]);
}

/** Hands the joint account back whole, as demo:reset left it. */
function clearTransactionShare() {
    return artisan([
        'tinker',
        '--execute',
        `$user = App\\Models\\User::where('email', '${EMAIL}')->firstOrFail();
         $account = $user->accounts()->where('name', '${SHARED_ACCOUNT}')->firstOrFail();
         App\\Models\\Account::whereKey($account->id)->update(['ownership_percentage' => 100]);
         App\\Models\\Transaction::query()->whereBelongsTo($account)->update(['ownership_percentage' => null]);`,
    ]);
}

const MONTHLY_GOAL_NAME = 'Rainy day fund';

/**
 * A monthly goal with half a year behind it, so its page has months met and
 * missed, a streak and a month in progress to show. Created in the second day
 * of its first month, so that month is judged rather than partial, and run
 * through the daily command so its months are opened and closed the way they
 * are in production. It clears its own goal first, so a re-run does not pile
 * them up whatever order the seeds run in.
 */
function seedMonthlyGoal() {
    return artisan([
        'tinker',
        '--execute',
        `$user = App\\Models\\User::where('email', '${EMAIL}')->firstOrFail();
         App\\Models\\SavingsGoal::query()->where('user_id', $user->id)->where('name', '${MONTHLY_GOAL_NAME}')->forceDelete();
         $label = $user->labels()->create([
             'name' => '${MONTHLY_GOAL_NAME}',
             'color' => App\\Enums\\LabelColor::Blue->value,
             'source' => App\\Enums\\LabelSource::SavingsGoal,
         ]);
         $goal = $user->savingsGoals()->create([
             'label_id' => $label->id,
             'name' => '${MONTHLY_GOAL_NAME}',
             'kind' => App\\Enums\\SavingsGoalKind::Monthly,
             'monthly_target_type' => App\\Enums\\MonthlyTargetType::Amount,
             'monthly_target_amount' => 30000,
             'target_amount' => 0,
             'initial_amount' => 0,
         ]);
         $goal->forceFill(['created_at' => now()->subMonthsNoOverflow(5)->startOfMonth()->addDay()])->save();

         $account = $user->accounts()->where('name', '${ACCOUNT}')->firstOrFail();
         $savings = $user->categories()->where('type', 'savings')->first();

         // Oldest first: met, met, missed, met, met, and this month on its way.
         foreach ([5 => 32000, 4 => 30000, 3 => 21000, 2 => 38000, 1 => 36000, 0 => 15000] as $month => $amount) {
             $account->transactions()->create([
                 'user_id' => $user->id,
                 'category_id' => $savings?->id,
                 'description' => 'Monthly transfer to savings',
                 'description_iv' => null,
                 'transaction_date' => now()->subMonthsNoOverflow($month)->startOfMonth()->addDays(2),
                 'amount' => -$amount,
                 'currency_code' => $user->currency_code ?? 'USD',
             ])->labels()->attach($label->id);
         }`,
    ]);
}

// Import files are written fresh rather than committed, so a screenshot of the
// mapping step can never drift from a fixture edited for some other reason.
function writeFixtures(existing) {
    const dir = mkdtempSync(join(tmpdir(), 'docs-shots-'));

    writeFileSync(
        join(dir, 'transactions.csv'),
        [
            'Date,Description,Amount,Balance',
            `${existing.date},${existing.description},${existing.amount},2841.55`,
            '2026-07-03,SPOTIFY PREMIUM,-10.99,2830.56',
            '2026-07-05,ACME CORP PAYROLL,3200.00,6030.56',
            '2026-07-08,SHELL SERVICE STATION,-61.40,5969.16',
            '2026-07-11,CITY TRANSIT MONTHLY,-75.00,5894.16',
            '2026-07-14,BLUE BOTTLE COFFEE,-6.75,5887.41',
        ].join('\n'),
        'utf8',
    );

    writeFileSync(
        join(dir, 'balances.csv'),
        [
            'Date,Balance',
            '05/03/2026,24180.00',
            '10/04/2026,25040.55',
            '08/05/2026,25890.10',
            '03/06/2026,26315.75',
            '12/07/2026,27102.40',
        ].join('\n'),
        'utf8',
    );

    return dir;
}

/**
 * One padded rectangle covering all of these elements: it lets a shot hold a
 * control together with the menu it opened even though the menu is portalled
 * somewhere else entirely, and it gives every shot the same breathing room,
 * which locator.screenshot() has no way to add.
 */
async function union(locators, padding = 14) {
    const viewport = locators[0].page().viewportSize();
    const boxes = (
        await Promise.all(locators.map((locator) => locator.boundingBox()))
    ).filter(Boolean);

    if (boxes.length === 0) {
        throw new Error('none of the elements to be captured are on screen');
    }

    const left = Math.max(0, Math.min(...boxes.map((b) => b.x)) - padding);
    const top = Math.max(0, Math.min(...boxes.map((b) => b.y)) - padding);
    const right = Math.max(...boxes.map((b) => b.x + b.width)) + padding;
    const bottom = Math.max(...boxes.map((b) => b.y + b.height)) + padding;

    return {
        x: left,
        y: top,
        width: Math.min(right, viewport.width) - left,
        height: Math.min(bottom, viewport.height) - top,
    };
}

const dialog = (page) => page.getByRole('dialog').last();

/**
 * A bottom drawer is as tall as the viewport whatever step it is showing, so
 * capturing the element itself is mostly empty space. Take its full width — it
 * spans the screen — but only the height between its heading and the button that
 * moves the step on.
 */
async function drawerClip(page) {
    const rows = await union([
        page.locator('[data-slot="drawer-header"]').last(),
        dialog(page).getByRole('button').last(),
    ]);

    return {
        x: 0,
        y: rows.y,
        width: page.viewportSize().width,
        height: rows.height,
    };
}

async function openTransactions(page) {
    await page.goto(`${BASE_URL}/transactions`, {
        waitUntil: 'domcontentloaded',
    });
    // The button the importer opens from, rather than the filter bar, whose
    // controls change with the viewport.
    await page
        .getByRole('button', { name: 'Import transactions' })
        .first()
        .waitFor();

    const dismiss = page.getByRole('button', { name: 'Dismiss' });

    if ((await dismiss.count()) > 0) {
        await dismiss.first().click();
    }

    await page.waitForTimeout(1200);
}

/**
 * The transaction importer opens on the account it will import into, so every
 * shot of a later step walks through that first.
 */
async function openImportDrawer(page) {
    await openTransactions(page);
    await page
        .getByRole('button', { name: 'Import transactions' })
        .first()
        .click();
    await dialog(page).waitFor();
    await page.waitForTimeout(800);
    await page.getByRole('radio', { name: new RegExp(ACCOUNT) }).click();
    await page.getByRole('button', { name: 'Next' }).click();
    await page.getByText('Upload File').waitFor();
    await page.waitForTimeout(600);
}

/**
 * The mark a row carries when it is one part of a split, and the trigger for
 * the popover listing the rest of them.
 */
const SPLIT_MARK = '[aria-label="This transaction is part of a split"]';

/**
 * Give the next part of a split its category. The label picker beside it is a
 * combobox too, so the category ones are told apart by the placeholder they are
 * still showing — which also means each call lands on the next part along.
 * Pass `trigger` to open a specific picker instead.
 */
async function pickCategory(
    page,
    name,
    trigger = dialog(page)
        .getByRole('combobox')
        .filter({ hasText: 'Uncategorized' })
        .first(),
) {
    await trigger.click();
    await page.getByPlaceholder('Search categories...').fill(name);
    await page
        .getByRole('option', { name: new RegExp(name) })
        .first()
        .click();
    await page.waitForTimeout(300);
}

async function openSavingsGoal(page, features) {
    await page.goto(`${BASE_URL}/savings-goals/${features.goal}`, {
        waitUntil: 'domcontentloaded',
    });
    await page.getByRole('button', { name: 'Link transactions' }).waitFor();
    // The pointer lands mid-page on navigation, which is over the progress
    // chart, and the chart answers with a tooltip that has no business being in
    // the picture.
    await page.mouse.move(0, 0);
    await page.waitForTimeout(1200);
}

async function openAccount(page) {
    await page.goto(`${BASE_URL}/accounts`, { waitUntil: 'domcontentloaded' });
    await page.getByText(ACCOUNT).first().click();
    await page.waitForURL(/\/accounts\//);
    await page.waitForTimeout(1500);
}

/**
 * Onboarded a few days ago, so the full import is open to the account and
 * Settings shows the days it has left rather than nothing.
 */
function seedFullImportWindow() {
    artisan([
        'tinker',
        '--execute',
        `App\\Models\\User::where('email', '${EMAIL}')->firstOrFail()
             ->forceFill(['onboarded_at' => now()->subDays(3)])->save();`,
    ]);
}

/**
 * The synthetic Banktrack export the importer's own tests read: no real person,
 * account or IBAN in it, which is the only kind of file a public screenshot may
 * show.
 */
const BANKTRACK_EXPORT = 'resources/js/lib/__fixtures__/banktrack-sample.csv';

/**
 * Take back every full import of the account, the way Settings' Undo does but
 * without waiting for the queue. A second import of the same file goes into the
 * accounts and categories the first one created, so without this the dark shots
 * would show a re-import where the light ones showed a first import.
 */
function undoFullImports() {
    artisan([
        'tinker',
        '--execute',
        `$user = App\\Models\\User::where('email', '${EMAIL}')->firstOrFail();
         foreach (App\\Models\\Import::query()->whereBelongsTo($user)->get() as $import) {
             app(App\\Services\\Imports\\ImportUndoer::class)->undo($import);
             $import->delete();
         }`,
    ]);
}

/**
 * Open the full import on an export — the Banktrack one unless told otherwise —
 * and walk it forward until the step with this title is on screen.
 */
async function openFullImport(
    page,
    stepTitle = null,
    { files = BANKTRACK_EXPORT, source = 'Banktrack' } = {},
) {
    undoFullImports();
    await page.goto(`${BASE_URL}/settings/import/new`, {
        waitUntil: 'domcontentloaded',
    });
    await page.getByTestId('full-import-file-input').setInputFiles(files);
    await page.getByText(`${source} format recognized.`).waitFor();

    if (stepTitle !== null) {
        const target = page.getByRole('heading', { level: 1, name: stepTitle });

        // Six steps at most; past that the title is wrong, not slow.
        for (let step = 0; step < 6 && !(await target.isVisible()); step++) {
            await page.getByRole('button', { name: 'Continue' }).click();
            await page.waitForTimeout(800);
        }

        if (!(await target.isVisible())) {
            throw new Error(`the full import never reached "${stepTitle}"`);
        }
    }

    // Continue sits at the foot of a long step, and the next step opens
    // wherever the last one was scrolled to.
    await page.evaluate(() => window.scrollTo(0, 0));
    await page.mouse.move(0, 0);
    await page.waitForTimeout(600);
}

/** A wizard step's "Step 3 of 6" and its title, the top of every step's frame. */
function stepHeading(page) {
    return page.getByRole('heading', { level: 1 }).locator('xpath=..');
}

/** The rounded card a piece of text sits in, so a frame ends on its border. */
function cardAround(locator) {
    return locator.locator(
        'xpath=ancestor::div[contains(@class, "rounded-xl")][1]',
    );
}

/**
 * The AI's column suggestion, answered here instead of by TypeSafe AI: a local
 * server has no key for it, and a screenshot should not depend on an outside
 * service. The answer is the one the real endpoint would give for these
 * headers, so the step lands in the same "Suggested by AI" state. The gate
 * still has to be open, which takes any TYPESAFE_API_KEY in the local `.env`.
 */
const AI_SUGGESTED_FIELDS = {
    transaction: {
        Date: 'transaction_date',
        Description: 'description',
        Amount: 'amount',
        Balance: 'balance',
        Type: 'transaction_type',
    },
    balance: { Date: 'balance_date', Balance: 'balance' },
};

const COLUMN_SUGGESTIONS = '**/api/import/column-suggestions';

async function answerColumnSuggestions(page) {
    // One handler however many shots ask for it on the same page.
    await page.unroute(COLUMN_SUGGESTIONS);
    await page.route(COLUMN_SUGGESTIONS, async (route) => {
        const { kind, columns } = route.request().postDataJSON();
        const fields = {};

        columns.forEach(({ header }, index) => {
            const field = AI_SUGGESTED_FIELDS[kind]?.[header];

            if (field) {
                fields[field] = { column: header, index, confidence: 0.98 };
            }
        });

        await route.fulfill({ json: { data: fields, cached: false } });
    });
}

/**
 * The badge only shows while the mapping is the AI's suggestion. A layout an
 * earlier run saved for the account is used instead of asking, so ask by hand
 * when the button is what is on screen.
 */
async function showAiSuggestion(page) {
    const badge = dialog(page).getByText('Suggested by AI');
    // Disabled while a suggestion is already on its way.
    const button = dialog(page).getByRole('button', {
        name: 'Detect columns with AI',
        disabled: false,
    });

    await badge.or(button).first().waitFor({ timeout: 15000 });

    if (!(await badge.isVisible())) {
        await button.click();
    }

    await badge.waitFor({ timeout: 15000 });
    await page.waitForTimeout(600);
}

/** The transaction importer on the mapping step of this file, as the AI left it. */
async function openMappingStep(page, file) {
    await answerColumnSuggestions(page);
    await openImportDrawer(page);
    await page.locator('input[type="file"]').setInputFiles(file);
    await page.waitForTimeout(1200);
    await page.getByRole('button', { name: 'Next' }).click();
    await page.getByText('Map Columns').waitFor();
    await showAiSuggestion(page);
}

/** The broker importer's own fixtures, uploaded as the broker hands them out. */
const BROKER_FIXTURES = 'resources/js/lib/__fixtures__';

/** The link the account step offers someone with no broker account yet. */
const IMPORT_WITHOUT_ACCOUNT = "Upload the file and we'll create it";

/** The importer on its account step, with the way on for a new broker account. */
async function openBrokerImporter(page) {
    await openTransactions(page);
    await page
        .getByRole('button', { name: 'Import transactions' })
        .first()
        .click();
    await dialog(page).waitFor();
    await page.getByRole('button', { name: IMPORT_WITHOUT_ACCOUNT }).waitFor();
    await page.waitForTimeout(800);
}

/**
 * The importer for someone whose broker account is not in the app yet: past
 * the account step without picking one, a broker file chosen and recognised.
 */
async function uploadBrokerFile(page, file) {
    await openBrokerImporter(page);
    await page.getByRole('button', { name: IMPORT_WITHOUT_ACCOUNT }).click();
    await page.getByText('Upload File').waitFor();
    await page
        .locator('input[type="file"]')
        .setInputFiles(join(BROKER_FIXTURES, file));
    await page.locator('[data-slot="drawer-header"]').last().waitFor();
    await page.waitForTimeout(1500);
}

/** The broker step of a recognised file, opened from the upload step. */
async function openBrokerStep(page, file, heading) {
    await uploadBrokerFile(page, file);
    await page.getByRole('button', { name: 'Next' }).click();
    await page.getByText(heading).first().waitFor();
    await page.waitForTimeout(800);
}

/** Every amount positive, and a column saying which way the money went. */
function writeTypeColumnFixture() {
    const path = join(mkdtempSync(join(tmpdir(), 'docs-shots-')), 'typed.csv');

    writeFileSync(
        path,
        [
            'Date,Description,Amount,Type',
            '2026-07-02,FRESH MARKET,45.90,Expense',
            '2026-07-05,ACME CORP PAYROLL,2500.00,Income',
            '2026-07-08,SHELL SERVICE STATION,61.40,Expense',
            '2026-07-11,CITY TRANSIT MONTHLY,75.00,Expense',
            '2026-07-14,ONLINE STORE REFUND,12.00,Refund',
        ].join('\n'),
        'utf8',
    );

    return path;
}

/**
 * The importer's own synthetic Money Pro export, cut in two the way Money Pro
 * cuts a long one, so the file step shows several files read as one.
 */
function moneyProExport() {
    const [header, ...rows] = readFileSync(
        'resources/js/lib/__fixtures__/money-pro-sample.csv',
        'utf8',
    )
        .trim()
        .split('\n');
    const dir = mkdtempSync(join(tmpdir(), 'docs-shots-'));
    const half = Math.ceil(rows.length / 2);

    const files = [rows.slice(0, half), rows.slice(half)].map((part, index) => {
        const path = join(dir, `money-pro-export-${index + 1}.csv`);
        writeFileSync(path, [header, ...part].join('\n'), 'utf8');

        return path;
    });

    return { files, source: 'Money Pro' };
}

/**
 * The transactions of the joint account, in the desktop table: narrower than
 * 1280px it turns into the compact list, and only the table has a row menu.
 * Seeds the shares first; see seedTransactionShare(). Resolves to the rows
 * that are transactions, not the date headings between them.
 */
async function openSharedAccount(page, features) {
    seedTransactionShare();
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto(
        `${BASE_URL}/transactions?account_ids[]=${features.sharedAccount}`,
        { waitUntil: 'domcontentloaded' },
    );

    const rows = page
        .locator('tbody tr')
        .filter({ has: page.getByRole('button', { name: 'Open menu' }) });
    await rows.nth(1).waitFor();
    await page.waitForTimeout(800);

    return rows;
}

/** What a shot changed that the shots after it must not see. */
const AFTER_SHOT = {
    'transaction-share-dialog': clearTransactionShare,
    'transaction-share-list': clearTransactionShare,
};

/**
 * Each shot leaves the app on the screen it wants and returns what to capture:
 * the elements to frame, or a rectangle when the element's own box is not what
 * should be in the picture.
 */
const SHOTS = {
    'transaction-filters': async (page) => {
        await openTransactions(page);
        await page
            .getByRole('button', { name: 'Filters', exact: true })
            .click();
        await page.locator('[data-test="transaction-filters-panel"]').waitFor();
        await page.waitForTimeout(500);

        return [
            page.locator('[data-test="transaction-filters"]'),
            page.locator('[data-test="transaction-filters-panel"]'),
        ];
    },

    'saved-filters': async (page) => {
        await openTransactions(page);
        // The trigger is addressed by attribute rather than by role: an open
        // Radix menu marks the rest of the page aria-hidden, which takes the
        // button it was opened from out of the accessibility tree.
        const trigger = page.locator('[aria-label="Saved filters"]');

        await trigger.click();
        await page.getByRole('menu').waitFor();
        await page.waitForTimeout(400);

        return [trigger, page.getByRole('menu')];
    },

    'bulk-actions-bar': async (page) => {
        // The bar stops shrinking before 900px and clips its own controls, so it
        // is the one shot taken at a desktop width.
        await page.setViewportSize({ width: 1280, height: 900 });
        await openTransactions(page);

        // Only the body's checkboxes: the one in the header selects everything,
        // which is a different state of the bar.
        const checkboxes = page.locator('tbody').getByRole('checkbox');
        const count = Math.min(await checkboxes.count(), 3);

        for (let index = 0; index < count; index++) {
            await checkboxes.nth(index).click();
        }

        const bar = page.locator('[data-test="bulk-actions-bar"]');
        await bar.waitFor();
        await page.waitForTimeout(600);

        return [bar];
    },

    'create-transaction-dialog': async (page) => {
        await openQuickAdd(page);
        await page.getByRole('button', { name: 'More options' }).click();
        await page.waitForTimeout(300);
        await pickCategory(page, 'Cafes, restaurants');

        return [dialog(page)];
    },

    'import-transactions-upload': async (page, fixtures) => {
        await openImportDrawer(page);
        await page
            .locator('input[type="file"]')
            .setInputFiles(join(fixtures, 'transactions.csv'));
        await page.waitForTimeout(1200);

        return drawerClip(page);
    },

    'import-transactions-mapping': async (page, fixtures) => {
        await openMappingStep(page, join(fixtures, 'transactions.csv'));

        return drawerClip(page);
    },

    'import-transactions-type-column': async (page) => {
        await openMappingStep(page, writeTypeColumnFixture());
        await dialog(page).getByText('Optional fields').click();

        const row = page
            .locator('label[for="type-column"]')
            .locator('xpath=..');
        await row.locator('label[for^="expense-type-"]').first().waitFor();
        await row.scrollIntoViewIfNeeded();
        await page.waitForTimeout(600);

        return [row];
    },

    'import-transactions-preview': async (page, fixtures) => {
        await openImportDrawer(page);
        await page
            .locator('input[type="file"]')
            .setInputFiles(join(fixtures, 'transactions.csv'));
        await page.waitForTimeout(1200);
        await page.getByRole('button', { name: 'Next' }).click();
        await page.getByText('Map Columns').waitFor();
        await page.waitForTimeout(1000);
        await page
            .getByRole('button', { name: 'Preview Transactions' })
            .click();
        await page.waitForTimeout(2000);

        return drawerClip(page);
    },

    'broker-import-without-account': async (page) => {
        await openBrokerImporter(page);

        return drawerClip(page);
    },

    'broker-import-trade-republic-upload': async (page) => {
        await uploadBrokerFile(page, 'trade-republic-sample.csv');
        await page.getByText('This is a Trade Republic export').waitFor();

        return drawerClip(page);
    },

    'broker-import-trade-republic': async (page) => {
        await openBrokerStep(
            page,
            'trade-republic-sample.csv',
            'Trade Republic accounts',
        );

        return drawerClip(page);
    },

    'broker-import-trade-republic-preview': async (page) => {
        await openBrokerStep(
            page,
            'trade-republic-sample.csv',
            'Trade Republic accounts',
        );
        await page.getByRole('button', { name: 'Preview' }).click();
        await page.getByText('Cash today').waitFor();
        await page.waitForTimeout(2000);

        return drawerClip(page);
    },

    'broker-import-myinvestor-cash': async (page) => {
        await openBrokerStep(
            page,
            'myinvestor-cash.xlsx',
            'MyInvestor current account',
        );

        return drawerClip(page);
    },

    'broker-import-myinvestor-securities': async (page) => {
        await openBrokerStep(
            page,
            'myinvestor-salida.xlsx',
            'MyInvestor portfolio',
        );

        return drawerClip(page);
    },

    'import-balances-mapping': async (page, fixtures) => {
        await answerColumnSuggestions(page);
        await openAccount(page);
        await page.getByRole('button', { name: 'Import balances' }).click();
        await dialog(page).waitFor();
        await page.waitForTimeout(800);
        await page
            .locator('input[type="file"]')
            .setInputFiles(join(fixtures, 'balances.csv'));
        await page.waitForTimeout(1200);
        await page.getByRole('button', { name: 'Next' }).click();
        await page.getByText('Map Columns').waitFor();
        await showAiSuggestion(page);

        return drawerClip(page);
    },

    'balances-modal': async (page) => {
        await openAccount(page);
        await page.getByRole('button', { name: 'More options' }).click();
        await page.getByRole('menuitem', { name: /See balances/ }).click();
        await dialog(page).waitFor();
        await page.waitForTimeout(1500);

        return [dialog(page)];
    },

    'split-transaction-dialog': async (page) => {
        // The row menu the split is reached from lives in a column the table
        // drops below desktop width.
        await page.setViewportSize({ width: 1280, height: 900 });
        await openTransactions(page);

        // The table groups rows under a date heading that is a row of its own,
        // so a row is only a transaction if it carries the actions menu. And it
        // must not already be a part: the menu on a part offers merging the
        // split back, not splitting again.
        const row = page
            .locator('tbody tr')
            .filter({ has: page.getByRole('button', { name: 'Open menu' }) })
            .filter({ hasNot: page.locator(SPLIT_MARK) })
            .filter({ hasText: 'Groceries' })
            .first();

        await row.getByRole('button', { name: 'Open menu' }).click();
        await page
            .getByRole('menuitem', { name: 'Split', exact: true })
            .click();
        await dialog(page).waitFor();
        await page.waitForTimeout(600);

        await pickCategory(page, 'Groceries');
        await pickCategory(page, 'Gifts');

        // Typing one amount and handing over the remainder is what makes the
        // shot balanced without the script having to know what the row was
        // worth: the dialog does that arithmetic itself.
        await page.locator('#split-amount-0').fill('20.00');
        await page
            .getByRole('button', { name: /Give the rest to split/ })
            .click();
        await page.waitForTimeout(500);

        return [dialog(page)];
    },

    'transaction-share-dialog': async (page, fixtures, features) => {
        const rows = await openSharedAccount(page, features);

        // The first row follows the account's 50%, so the dialog shows both
        // the share being picked and the account's it would replace.
        await rows.first().getByRole('button', { name: 'Open menu' }).click();
        await page.getByRole('menuitem', { name: /^My share/ }).click();
        await dialog(page).waitFor();
        await dialog(page)
            .getByRole('button', { name: '25%', exact: true })
            .click();
        await page.waitForTimeout(500);

        return [dialog(page)];
    },

    'transaction-share-list': async (page, fixtures, features) => {
        const rows = await openSharedAccount(page, features);

        // Clipped to the two rows rather than padded: rows sit flush, so the
        // padding union() adds would slice into the rows around them.
        const framed = await union([rows.nth(0), rows.nth(1)]);
        const top = (await rows.nth(0).boundingBox()).y;
        const second = await rows.nth(1).boundingBox();

        return {
            ...framed,
            y: top,
            height: second.y + second.height - top,
        };
    },

    'split-parts-list': async (page, fixtures, features) => {
        // The row is wider than 900px and would be cut off mid-description.
        await page.setViewportSize({ width: 1280, height: 900 });
        await openTransactions(page);

        const row = page
            .locator('tbody tr')
            .filter({ has: page.locator(SPLIT_MARK) })
            .first();
        await row.waitFor();
        await row.locator(SPLIT_MARK).click();

        // Only the row that was clicked, not both parts: the popover opens
        // downwards over whatever follows, so framing the pair would mean
        // framing one row and the thing covering the other.
        const popover = page.locator('[data-slot="popover-content"]');
        await popover.waitFor();
        await page.waitForTimeout(500);

        log(`split parts of "${features.split}"`);

        // Clipped rather than framed: rows sit flush against each other, so the
        // padding union() adds would put a sliced-off half of the row above
        // into the picture.
        const framed = await union([row, popover]);
        const top = (await row.boundingBox()).y;

        return { ...framed, y: top, height: framed.y + framed.height - top };
    },

    'savings-goal-progress': async (page, fixtures, features) => {
        await openSavingsGoal(page, features);

        const cards = page.locator('[data-slot="card"]');
        await cards.nth(1).waitFor();
        // The chart animates its line in, so it is given time to settle before
        // the shutter rather than caught halfway.
        await page.waitForTimeout(2500);

        return [cards.nth(0), cards.nth(1)];
    },

    'savings-goal-link-transactions': async (page, fixtures, features) => {
        // The dialog grows to fill the viewport, and a full 1000px of tick
        // boxes is a tower of repeated rows by the time it reaches a column of
        // prose. Eight rows say the same thing.
        await page.setViewportSize({ width: 900, height: 720 });
        await openSavingsGoal(page, features);
        await page.getByRole('button', { name: 'Link transactions' }).click();
        await dialog(page).waitFor();
        await page.waitForTimeout(1500);

        return [dialog(page)];
    },

    'monthly-savings-goal-create': async (page) => {
        await page.goto(`${BASE_URL}/budgets`, {
            waitUntil: 'domcontentloaded',
        });
        await page.getByRole('button', { name: 'Create' }).first().click();
        await page.getByRole('menuitem', { name: 'Savings Goal' }).click();
        await dialog(page).waitFor();
        await dialog(page)
            .getByRole('radio', { name: 'Monthly (recurring)' })
            .click();
        await dialog(page).getByLabel('Goal Name').fill('Holiday fund');
        await dialog(page).getByLabel('I want to save every month').fill('250');
        await page.waitForTimeout(800);

        return [dialog(page)];
    },

    'monthly-savings-goal-detail': async (page, fixtures, features) => {
        await page.setViewportSize({ width: 1280, height: 1300 });
        await page.goto(`${BASE_URL}/savings-goals/${features.monthlyGoal}`, {
            waitUntil: 'domcontentloaded',
        });
        const chart = page.getByText('Saved each month');
        await chart.waitFor();
        await page.mouse.move(0, 0);
        // The bars grow in; caught before they settle they read as short.
        await page.waitForTimeout(2500);

        // From the header row (name, rule, Edit and Archive) down to the
        // chart, so the summary cards between them come along.
        const header = page
            .getByRole('heading', { name: MONTHLY_GOAL_NAME })
            .locator(
                'xpath=ancestor::div[contains(@class, "justify-between")][1]',
            );

        return [header, cardAround(chart)];
    },

    'labels-settings': async (page) => {
        await page.goto(`${BASE_URL}/settings/labels`, {
            waitUntil: 'domcontentloaded',
        });

        const table = page.locator('[data-test="labels-table"]');
        await table.waitFor();
        await page.waitForTimeout(1000);

        return [table];
    },

    // The full import shots run in this order: the done shot is the one that
    // actually imports, and the Settings shot shows that import in its history.

    'full-import-file': async (page) => {
        await openFullImport(page);

        return [
            stepHeading(page),
            cardAround(page.getByText('Banktrack format recognized.')),
        ];
    },

    'full-import-money-pro-files': async (page) => {
        await openFullImport(page, null, moneyProExport());

        return [
            stepHeading(page),
            cardAround(page.getByText('Money Pro format recognized.')),
        ];
    },

    'full-import-money-pro-currencies': async (page) => {
        await page.setViewportSize({ width: 900, height: 1400 });
        await openFullImport(page, 'Check the columns', moneyProExport());

        // From the section's heading down to the picker of its last symbol.
        const currencies = page.getByText('Currencies', { exact: true });
        const lastPicker = page
            .getByRole('combobox', { name: /^Currency of / })
            .last();
        await currencies.evaluate((element) =>
            element.scrollIntoView({ block: 'start' }),
        );
        await page.waitForTimeout(600);

        return [
            currencies,
            lastPicker,
            page.getByText(/^In \d+ amounts?/).last(),
        ];
    },

    'full-import-columns': async (page) => {
        // Tall enough to reach the category row, which is where the
        // subcategory separator shows what it does.
        await page.setViewportSize({ width: 900, height: 1150 });
        await openFullImport(page, 'Check the columns');

        // The whole category row: the column, the separator and the
        // parent › child it turns the sample into.
        return [
            stepHeading(page),
            page
                .getByText('Empresa › Gastos Empresa')
                .locator('xpath=../../..'),
        ];
    },

    'full-import-accounts': async (page) => {
        await page.setViewportSize({ width: 900, height: 1200 });
        await openFullImport(page, 'Your accounts');
        // The banks are looked up once the step opens; the custom bank is
        // only proposed once that lookup has come back empty.
        const customBank = page.getByText('New bank «MyInvestor»');
        await customBank.waitFor();
        await page.waitForTimeout(600);

        // Down to the end of the card holding the bank of the user's own.
        return [stepHeading(page), cardAround(customBank)];
    },

    'full-import-categories': async (page) => {
        await openFullImport(page, 'Your categories');

        // Down to the last subcategory of the first new category: the row
        // holds the name, prefixed with a ›, and its count.
        return [
            stepHeading(page),
            page.getByText(/^›\s*Viajes$/).locator('xpath=../..'),
        ];
    },

    'full-import-done': async (page) => {
        await openFullImport(page, 'Ready to import');
        await page
            .getByRole('button', { name: /^Import \d+ transactions$/ })
            .click();
        // The import runs on the queue, behind whatever `demo:reset` left
        // there, so this can take a few minutes on a freshly seeded account.
        const failed = page.getByText('The import stopped before it finished');
        await page
            .getByText('Transactions imported')
            .or(failed)
            .waitFor({ timeout: 600000 });

        if (await failed.isVisible()) {
            throw new Error('the import failed; see the queue log');
        }

        await page.waitForTimeout(1500);

        // The column the done screen is laid out in: the tick above the
        // heading down to the links under the counts.
        return [page.getByRole('heading', { level: 1 }).locator('xpath=../..')];
    },

    'full-import-settings': async (page) => {
        await page.goto(`${BASE_URL}/settings/import`, {
            waitUntil: 'domcontentloaded',
        });

        // Only there once the done shot has imported: without it the shot
        // fails here instead of capturing an empty history.
        const history = page.getByRole('heading', { name: 'Imports' });
        await history.waitFor({ timeout: 5000 });
        await page.getByRole('button', { name: 'Undo' }).waitFor();
        await page.waitForTimeout(800);

        return [
            page.getByRole('heading', { name: 'Import from another app' }),
            history.locator('xpath=..'),
        ];
    },
};

const CREDIT_CARD = 'Visa Card';

/**
 * `demo:reset` seeds no credit card, so one is written here: a limit, monthly
 * statement dates whose last closing was twelve days ago, a few weeks of
 * purchases across the statement waiting for its charge and the open cycle,
 * and a payment on that statement. That gives the usage chart a line to draw,
 * a limit to draw it against and a payment dot.
 */
function seedCreditCard() {
    return artisan([
        'tinker',
        '--execute',
        `$user = App\\Models\\User::where('email', '${EMAIL}')->firstOrFail();
         $user->accounts()->where('name', '${CREDIT_CARD}')->get()->each->forceDelete();

         $card = $user->accounts()->create([
             'name' => '${CREDIT_CARD}',
             'currency_code' => $user->currency_code ?? 'USD',
             'type' => App\\Enums\\AccountType::CreditCard,
         ]);
         $closing = now()->subDays(12)->startOfDay();
         $card->creditCardDetail()->create([
             'credit_limit' => 300000,
             'statement_closing_date' => $closing->toDateString(),
             'payment_due_date' => $closing->copy()->addDays(20)->toDateString(),
         ]);

         $categories = $user->categories()->get()->keyBy('name');
         $fallback = $user->categories()->where('type', 'expense')->orderBy('name')->first();
         $transfer = $user->categories()->where('type', 'transfer')->orderBy('name')->first();
         $purchases = [
             [38, 'Whole Foods Market', -11240, 'Groceries'],
             [33, 'Shell Gas Station', -6480, 'Fuel'],
             [29, 'Amazon.com', -18999, null],
             [24, 'Trader Joe\\'s', -7315, 'Groceries'],
             [19, 'Downtown Parking', -2400, 'Parking'],
             [15, 'Best Buy', -32999, null],
             [10, 'Safeway Supermarket', -9420, 'Groceries'],
             [6, 'Shell Gas Station', -5860, 'Fuel'],
             [3, 'Amazon.com', -4599, null],
             [1, 'Costco Wholesale', -15230, 'Groceries'],
         ];
         foreach ($purchases as [$daysAgo, $description, $amount, $category]) {
             $card->transactions()->create([
                 'user_id' => $user->id,
                 'category_id' => ($categories[$category] ?? $fallback)?->id,
                 'description' => $description,
                 'description_iv' => null,
                 'transaction_date' => now()->subDays($daysAgo)->startOfDay(),
                 'amount' => $amount,
                 'currency_code' => $card->currency_code,
             ]);
         }

         // Booked after the closing, so it pays the statement still waiting
         // for its charge and lowers what is used.
         $card->transactions()->create([
             'user_id' => $user->id,
             'category_id' => $transfer?->id,
             'description' => 'Card payment',
             'description_iv' => null,
             'transaction_date' => $closing->copy()->addDays(5),
             'amount' => 30000,
             'currency_code' => $card->currency_code,
         ]);`,
    ]);
}

async function openCreditCard(page) {
    await page.goto(`${BASE_URL}/accounts`, { waitUntil: 'domcontentloaded' });
    await page.getByText(CREDIT_CARD).first().click();
    await page.waitForURL(/\/accounts\//);
    await page.getByText('Credit limit', { exact: true }).waitFor();
    await page.mouse.move(0, 0);
    await page.waitForTimeout(1500);
}

SHOTS['credit-card-usage'] = async (page) => {
    await openCreditCard(page);

    return [cardAround(page.getByText('Credit limit', { exact: true }))];
};

/**
 * The create dialog as it opens, collapsed, with an expense typed in: the
 * state every manual transaction starts from.
 */
async function openQuickAdd(page) {
    await openTransactions(page);
    // The list's own button: the header one only shows for some users.
    await page.getByTestId('add-transaction-button').click();
    await dialog(page).waitFor();
    await page
        .getByPlaceholder('Transaction description')
        .fill('Dinner with friends');
    await dialog(page).locator('#amount').fill('45.50');
    await page.waitForTimeout(400);
}

SHOTS['transaction-quick-add'] = async (page) => {
    await openQuickAdd(page);
    await pickCategory(
        page,
        'Cafes, restaurants',
        dialog(page).getByTestId('category-chip'),
    );

    return [dialog(page)];
};

SHOTS['transaction-amount-filter'] = async (page) => {
    await openTransactions(page);
    await page.getByRole('button', { name: 'Filters', exact: true }).click();

    const panel = page.locator('[data-test="transaction-filters-panel"]');
    await panel.waitFor();
    await panel.getByTestId('filter-amount-max').fill('30');
    await page.waitForTimeout(800);

    return [
        panel.getByText('Amount', { exact: true }),
        panel.getByTestId('filter-amount-max'),
    ];
};

/**
 * The banks the picker lists come from Enable Banking, whose sandbox serves a
 * handful of test banks ("Mock ASPSP" among them). The request is answered here
 * instead, with real Spanish banks and their real Enable Banking logos, and with
 * Trade Republic badged beta as `banking.beta_banks` does in production. The
 * brokers and exchanges are added by the dialog itself, as they are for users.
 */
const PICKER_BANKS = [
    ['Banco Santander', false],
    ['BBVA', false],
    ['CaixaBank', false],
    ['ING', false],
    ['Openbank', false],
    ['Trade Republic', true],
].map(([name, beta]) => ({
    name,
    country: 'ES',
    logo: `https://enablebanking.com/brands/ES/${encodeURIComponent(name)}/`,
    maximum_consent_validity: 7776000,
    beta,
}));

async function openBankPicker(page) {
    await page.route('**/open-banking/institutions?*', (route) =>
        route.fulfill({ json: PICKER_BANKS }),
    );
    await page.goto(`${BASE_URL}/settings/connections`, {
        waitUntil: 'domcontentloaded',
    });
    await page.getByRole('button', { name: 'Connect Bank' }).click();
    await dialog(page).getByRole('combobox').click();
    await page.getByRole('option', { name: 'Spain' }).click();
    await dialog(page).getByRole('button', { name: 'Continue' }).click();
    await dialog(page).getByPlaceholder('Search banks...').waitFor();
}

SHOTS['bank-picker'] = async (page) => {
    await openBankPicker(page);
    // Scrolled to the end of the list, where banks, brokers and both kinds of
    // beta badge (a curated bank, a new integration) sit side by side.
    const kraken = dialog(page).getByRole('button', { name: /Kraken/ });
    await kraken.scrollIntoViewIfNeeded();
    await dialog(page)
        .getByRole('button', { name: /Wise/ })
        .scrollIntoViewIfNeeded();
    await page.mouse.move(0, 0);
    // The logos come from Enable Banking's CDN, and a row whose logo has not
    // arrived yet renders with no logo at all.
    await page.waitForFunction(() =>
        [...document.querySelectorAll('[role="dialog"] img')].every(
            (image) => image.complete,
        ),
    );
    await page.waitForTimeout(600);

    return [dialog(page)];
};

SHOTS['api-key-form'] = async (page) => {
    await openBankPicker(page);
    await dialog(page).getByPlaceholder('Search banks...').fill('Kraken');
    await dialog(page)
        .getByRole('button', { name: /Kraken/ })
        .click();
    await dialog(page).getByRole('button', { name: 'Continue' }).click();
    await dialog(page).getByLabel('Private Key').waitFor();
    await page.mouse.move(0, 0);
    await page.waitForTimeout(800);

    return [dialog(page)];
};

/** Privacy mode is a per-browser setting, kept in local storage. */
const PRIVACY_MODE_KEY = 'privacy-mode-enabled';

function setPrivacyMode(page, enabled) {
    return page.evaluate(
        ([key, on]) => localStorage.setItem(key, JSON.stringify(on)),
        [PRIVACY_MODE_KEY, enabled],
    );
}

/**
 * The dashboard with every deferred block drawn. Taller than the other shots,
 * because the net worth chart and the account cards only read as a dashboard
 * when they are seen together.
 */
async function openDashboard(page, { privacyMode = false } = {}) {
    await page.setViewportSize({ width: VIEWPORT.width, height: 1600 });
    await page.goto(`${BASE_URL}/dashboard`, { waitUntil: 'domcontentloaded' });
    await setPrivacyMode(page, privacyMode);
    await page.reload({ waitUntil: 'domcontentloaded' });
    await page.locator('[data-testid="net-worth-chart"]').waitFor();
    await page.getByText('Top spending categories').waitFor();
    await page.mouse.move(0, 0);
    await page.waitForTimeout(1500);
}

/** The accounts heading and the first two rows of account cards under it. */
function accountCards(page) {
    const heading = page.getByRole('heading', { level: 2, name: 'Accounts' });
    const cards = heading.locator('xpath=../following-sibling::div[1]/div');

    return [heading, cards.first(), cards.nth(3)];
}

SHOTS.dashboard = async (page) => {
    await openDashboard(page);

    return [
        cardAround(page.locator('[data-testid="net-worth-chart"]')),
        ...accountCards(page),
    ];
};

SHOTS['dashboard-privacy-reveal'] = async (page) => {
    try {
        await openDashboard(page, { privacyMode: true });
        // The first eye belongs to the net worth chart; the second is the
        // first account card's.
        await page
            .getByRole('button', { name: 'Show amounts in this block' })
            .nth(1)
            .click();
        await page.mouse.move(0, 0);
        await page.waitForTimeout(800);

        return accountCards(page);
    } finally {
        // The setting outlives the page, so the shots after this one would
        // otherwise be taken with every amount masked. The page on screen only
        // reads it on load, so the reveal is still there to be captured.
        await setPrivacyMode(page, false);
    }
};

const RULE_TITLE = 'Taxi rides';

/**
 * A rule with two groups of two conditions, the smallest shape that shows both
 * the condition drag handles and the group arrows. Seeded lazily, on the first
 * shot that needs it, so these shots stay self-contained.
 */
let taxiRuleSeeded = false;

function seedTaxiRule() {
    if (taxiRuleSeeded || process.env.SKIP_SEED === '1') {
        return;
    }

    taxiRuleSeeded = true;
    artisan([
        'tinker',
        '--execute',
        `$user = App\\Models\\User::where('email', '${EMAIL}')->firstOrFail();
         $user->automationRules()->where('title', '${RULE_TITLE}')->delete();
         $category = $user->categories()->where('name', 'like', 'Transport%')->first()
             ?? $user->categories()->where('type', 'expense')->orderBy('name')->first();
         $user->automationRules()->create([
             'title' => '${RULE_TITLE}',
             'priority' => 5,
             'rules_json' => ['and' => [
                 ['or' => [
                     ['in' => ['Uber', ['var' => 'description']]],
                     ['in' => ['Cabify', ['var' => 'description']]],
                 ]],
                 ['and' => [
                     ['<' => [['var' => 'amount'], -5]],
                     ['!=' => [['var' => 'account_name'], '${CREDIT_CARD}']],
                 ]],
             ]],
             'action_category_id' => $category?->id,
             'origin' => App\\Enums\\RuleOrigin::User,
         ]);`,
    ]);
}

/**
 * The cashflow page documents its Available reading as launched, while the
 * flag behind it is still off by default; switching it on draws Money Flow with
 * the centre node the page describes.
 */
let cashflowAvailableEnabled = false;

function enableCashflowAvailable() {
    if (cashflowAvailableEnabled || process.env.SKIP_SEED === '1') {
        return;
    }

    cashflowAvailableEnabled = true;
    artisan([
        'tinker',
        '--execute',
        `$user = App\\Models\\User::where('email', '${EMAIL}')->firstOrFail();
         Laravel\\Pennant\\Feature::for($user)->activate(App\\Features\\CashflowAvailableFree::class);`,
    ]);
}

SHOTS['automation-rule-builder'] = async (page) => {
    seedTaxiRule();
    await page.setViewportSize({ width: 900, height: 1300 });
    await page.goto(`${BASE_URL}/settings/automation-rules`, {
        waitUntil: 'domcontentloaded',
    });
    await page
        .getByRole('row')
        .filter({ hasText: RULE_TITLE })
        .getByRole('button', { name: 'Actions' })
        .click();
    await page.getByRole('menuitem', { name: 'Edit', exact: true }).click();
    await dialog(page).getByText('Add Group').waitFor();
    // The title opens focused and selected, which reads as a highlighted word.
    await dialog(page).getByText('Edit Automation Rule').click();
    await page.mouse.move(0, 0);
    await page.waitForTimeout(600);

    return [dialog(page)];
};

SHOTS['category-create-subcategory'] = async (page) => {
    await page.goto(`${BASE_URL}/settings/categories`, {
        waitUntil: 'domcontentloaded',
    });
    // An exact match: "Food delivery" and the like would also match a substring.
    const row = page
        .getByRole('row')
        .filter({ has: page.getByText('Food', { exact: true }) })
        .first();
    await row.getByRole('button', { name: 'Open menu' }).click();
    await page
        .getByRole('menuitem', { name: 'Create subcategory', exact: true })
        .click();
    await dialog(page).waitFor();
    await page.waitForTimeout(600);

    return [dialog(page)];
};

/**
 * The share of the Money Flow card the crop keeps: from just right of the
 * centre node to the edge, below the card title.
 */
const SANKEY_CROP = { left: 0.55, top: 0.15 };

SHOTS['cashflow-sankey-other'] = async (page) => {
    enableCashflowAvailable();
    await page.setViewportSize({ width: 1280, height: 1000 });
    // Last month rather than this one: a month in progress has its bills in
    // and its salary still to come, which draws a negative Available.
    const lastMonth = new Date();
    lastMonth.setDate(1);
    lastMonth.setMonth(lastMonth.getMonth() - 1);
    const period = `${lastMonth.getFullYear()}-${String(lastMonth.getMonth() + 1).padStart(2, '0')}`;
    await page.goto(`${BASE_URL}/cashflow?period=${period}&period_type=month`, {
        waitUntil: 'domcontentloaded',
    });

    const card = cardAround(page.getByText('Money Flow', { exact: true }));
    await card.scrollIntoViewIfNeeded();
    await card.getByText('Other', { exact: true }).last().click();
    await page.mouse.move(0, 0);
    await page.waitForTimeout(1500);

    // The demo account spends more than it earns, so the centre node reads
    // negative. Only the expense side and the opened "Other" are cropped in:
    // they are what the shot is for.
    const box = await card.boundingBox();
    const left = box.x + box.width * SANKEY_CROP.left;
    const top = box.y + box.height * SANKEY_CROP.top;

    return {
        x: left,
        y: top,
        width: box.x + box.width - left,
        height: box.y + box.height - top,
    };
};

async function main() {
    const wanted = process.argv.slice(2);
    const names = wanted.length > 0 ? wanted : Object.keys(SHOTS);

    for (const name of names) {
        if (!SHOTS[name]) {
            throw new Error(
                `Unknown shot "${name}". Known: ${Object.keys(SHOTS).join(', ')}`,
            );
        }
    }

    if (process.env.SKIP_SEED !== '1') {
        seedAccount();
        artisan([
            'tinker',
            '--execute',
            `$user = App\\Models\\User::where('email', '${EMAIL}')->firstOrFail();
             App\\Models\\SavedFilter::query()->where('user_id', $user->id)->delete();
             foreach ([
                 'Coffee shops' => ['search' => 'coffee'],
                 'Groceries' => ['search' => 'market'],
                 'Subscriptions' => ['search' => 'spotify'],
             ] as $name => $filters) {
                 App\\Models\\SavedFilter::query()->create([
                     'user_id' => $user->id,
                     'name' => $name,
                     'filters' => $filters,
                 ]);
             }`,
        ]);

        log('seeding a savings goal and a split');
        seedFeatures();

        log('seeding a monthly savings goal');
        seedMonthlyGoal();
        // Opens and closes the goal's months. It runs for every user in the
        // local database and may queue their month-end notices too.
        artisan(['savings-goals:generate-periods']);

        log('opening the full import window');
        seedFullImportWindow();

        log('seeding a credit card');
        seedCreditCard();
    }

    mkdirSync(OUT_DIR, { recursive: true });

    const fixtures = writeFixtures(seededTransaction());
    const features = seededFeatures();
    const browser = await launchBrowser();
    const failures = [];

    for (const theme of ['light', 'dark']) {
        const context = await browser.newContext({
            viewport: VIEWPORT,
            deviceScaleFactor: SCALE,
            colorScheme: theme,
            locale: 'en-US',
            storageState: themeCookie(theme),
        });

        const page = await context.newPage();
        await login(page, BASE_URL);

        for (const name of names) {
            const suffix = theme === 'dark' ? '-dark' : '';
            const path = `${OUT_DIR}/${name}${suffix}.png`;

            try {
                await page.setViewportSize(VIEWPORT);

                const target = await SHOTS[name](page, fixtures, features);
                const clip = Array.isArray(target)
                    ? await union(target)
                    : target;

                await page.screenshot({ path, clip });

                log(`${theme.padEnd(5)} ${path}`);
            } catch (error) {
                failures.push(`${name} (${theme}): ${error.message}`);
                log(`${theme.padEnd(5)} FAILED ${name}: ${error.message}`);
            } finally {
                AFTER_SHOT[name]?.();
            }
        }

        await context.close();
    }

    await browser.close();

    if (failures.length > 0) {
        process.stdout.write(`\n${failures.length} shot(s) failed:\n`);
        failures.forEach((failure) => process.stdout.write(`  - ${failure}\n`));
        process.exitCode = 1;
    }
}

await main();
