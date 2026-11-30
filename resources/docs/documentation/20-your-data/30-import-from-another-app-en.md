# Import from another app

Coming from another finance app? Bring its whole export over in one go: your accounts, your categories with their subcategories, every transaction with its notes, and the daily balances when the file has them.

{{TOC}}

## Quick start

1. Open **Settings → Import from another app**, or **Coming from another app?** on the accounts step while you set up your account.
2. Say where you are coming from and upload the file, or every file of the export.
3. Check the columns.
4. Decide what happens to each account.
5. Check the categories.
6. Review and import. It runs in the background, so you can close the tab.

## When you can use it

The full import is for moving in, not for every day. You can start one:

- While you are setting up your account.
- During the 15 days after you finish setting it up. The Settings page shows how many days are left.
- After that, on request: write to us and we can open it for your account.

Once those days are over, the Settings page stays for as long as you have an
import you can still undo. To bring a bank statement into one account at any
time, use [Import transactions](/documentation/transactions/import) instead.

![The Import from another app page in Settings, with the days left, what gets imported and the Start import button](/docs/documentation/full-import-settings.png)

## What your file needs

One export from your previous app, or a spreadsheet you kept yourself, in one
file or split into several:

- CSV, XLS, XLSX or Numbers, up to 10 MB each.
- One row per transaction.
- A date, an amount in a single column with expenses negative, and a description.
  Money Pro, which writes every amount without a sign, is the exception: see
  [Coming from Money Pro](#coming-from-money-pro).
- A column saying which account each row belongs to. Without one, choose **All
  rows are one account** and every row goes into a single account named after
  the file.

Your browser reads the file. To detect its columns, our AI provider only sees
the headers and the shape of the data, never your rows. Nothing is saved until
you confirm the last step, and only the columns you map are imported.

Coming from Banktrack or Money Pro? Their exports are recognized and filled in
for you: see [Import from Banktrack](/documentation/import-from-another-app/banktrack)
and [Coming from Money Pro](#coming-from-money-pro).

## The import, step by step

```mermaid
flowchart TD
    %% diagram: full-import-steps-en
    file[File] --> data[Your current data]
    data --> columns[Columns]
    columns --> accounts[Accounts]
    accounts --> categories[Categories]
    categories --> review[Review]
    review --> run[Import in the background]
```

### File

Pick where you are coming from: **Banktrack**, **Money Pro**, or **Another app
or my own spreadsheet**. Then upload the file. A Banktrack or Money Pro export is
recognized by its headers whichever you picked, and its columns are filled in
for you. With Banktrack, **How to export your data from Banktrack** spells out
the steps in Banktrack and links to the [full guide](/documentation/import-from-another-app/banktrack).

Some apps split one export into several files (Money Pro cuts it every 1,000
rows). Pick or drop them all at once, or add them with **Add another file**:
files with the same columns are read as one export. Each file is listed with its
rows, and a line sums up the files, the transactions and the months they cover.

- A file whose columns differ from the first is refused, naming both files, and
  you cannot continue until you remove it.
- A file with the same name as one already in the list is skipped.
- An unreadable row is reported with its file and row number, such as
  "export-part-2.csv, row 12".

![The file step with a Money Pro export in two files, both listed and the Money Pro format recognized](/docs/documentation/full-import-money-pro-files.png)

![The file step, with a Banktrack export uploaded and the Banktrack format recognized](/docs/documentation/full-import-file.png)

### Your current data

This step only appears when your space already has accounts.

- **Add to what I have** keeps everything. In the accounts step you can send a
  file account into one of your manual accounts, and the transactions it already
  has are skipped.
- **Start from scratch** deletes your manual accounts, with their transactions
  and balances, before importing. Your categories, labels and rules stay, and so
  do your connected accounts. It cannot be undone.

A connected account is never touched either way. If the file has transactions
from it, they go into a new manual account, so they never mix with the ones the
bank sends.

### Columns

Each piece of a transaction comes from one column of your file. Whisper Money
guesses what it can, you correct the rest, and the choice is remembered for the
next file from the same app.

With **Another app or my own spreadsheet**, when no saved choice fits the file,
the AI suggests which column holds the date, the amount, the description and the
other shared fields, and the step shows **Suggested by AI** while the mapping is
still its suggestion. Like everywhere else, it only sees each column's header and
the shape of its data, never your rows. The account, category and notes columns
are still worked out from the headers.

![The columns step, with the date, amount, description, account and category columns of a Banktrack export already matched](/docs/documentation/full-import-columns.png)

<div class="cards-wrapper">

<div class="card">
### Required

- **Date**, with its format.
- **Amount**, signed as in the file: a negative amount is an expense (except
  in a Money Pro export, whose type decides it).
- **Description**.
- **Account**: each different value becomes an account. Choose **All rows are
  one account** when the file has no such column.

</div>

<div class="card">
### Optional

- **Category**, with the **subcategory separator**: `Home, Repairs` becomes
  Home › Repairs, up to three levels.
- **Balance**, for the daily balances.
- **Notes**, **Currency**, **IBAN**.
- **Transaction ID**, so importing the file again duplicates nothing.
- **Ignored**, for rows the other app left out of its totals.

</div>
</div>

Below the columns, a preview shows how the first transactions will look. Rows
that cannot be read are listed with the reason, blank rows are skipped, and the
columns you leave unmapped are named so you know what stays behind.

### Accounts

Every account in the file is listed with its transactions, its dates and the
balances it carries. For each one, choose:

- **Create new account**.
- **Add to one of my accounts**: one of your manual accounts. A file account
  with the same name as one of them goes there by default.
- **Merge with another from the file**.
- **Don't import**.

The name, the type (checking, savings, credit card or others), the currency and
the bank can all be changed. The bank is looked up by name; when our list has no
match, a bank of your own is created with the name from the file. Cash accounts
get no bank. An IBAN is saved on the account, unless the file only shows part of
it.

![The accounts step, with four accounts from the file and a new bank created for one the list does not know](/docs/documentation/full-import-accounts.png)

#### Accounts that look inactive

Moving in often brings accounts you stopped using years ago. An account to be
created looks inactive when it ends at a zero balance (its last balance, or the
sum of its movements when the file has no balances), or when its last movement is
more than a year old. When any does, the step says how many and each one gets an
**Archive after import** box, already ticked.

Untick the ones you want to keep in view. The ticked ones are archived once the
import is done: they keep all their transactions and balances, and you can bring
them back any time from the bottom of the Accounts page. Accounts you send into one of
yours, merge, or leave out are never offered.

### Categories

Each category in the file is matched against yours by name. The ones you
already have are merged, names that only look alike are flagged **Similar,
review it**, and the rest are created with their subcategories. You can send any
of them into one of your categories instead.

Transfers get their own section:

- A category named "Traspasos Propios", "Transferencias propias" or "Own
  transfers", the way Banktrack and other apps name the transfers between your
  own accounts, goes to your **Own account** transfer category.
- Rows the other app marked as ignored go to a transfer category, **Other
  transfers** unless you pick another, so they count as neither spending nor
  income.

![The categories step, with the transfers section and the new categories listed with their subcategories](/docs/documentation/full-import-categories.png)

### Review

A summary of what will be created: new accounts, new categories, transactions
and daily balances. When transactions go into accounts you already have, it says
how many are new and about how many are already there. If you chose to start from
scratch, you confirm the deletion here.

### Import

The import runs in the background. You can close the tab and come back later:
the progress is waiting in Settings.

![The import finished, with the accounts, categories and transactions it brought in](/docs/documentation/full-import-done.png)

## Coming from Money Pro

Money Pro cuts its export into files of 1,000 rows, each holding every account.
Choose **Money Pro** and upload all of them at once. A Money Pro export in Spanish
is recognized by its headers (`Fecha`, `Cantidad`, `Cuenta`, `Monto recibido`,
`Cuenta de destino`, `Saldo`, `Tipo de transacción`), its columns are filled in,
and its subcategories are split at `:`.

Its amounts have no sign, so the transaction type decides what each row becomes:

| Tipo de transacción                | In Whisper Money                                                                                                          |
| ---------------------------------- | ------------------------------------------------------------------------------------------------------------------------- |
| Gasto                              | An expense: the amount comes in negative.                                                                                 |
| Ingreso                            | Income: the amount comes in positive.                                                                                     |
| Transferencia de dinero            | Two own transfers: the amount out of **Cuenta**, and **Monto recibido**, in its own currency, into **Cuenta de destino**. |
| Ajuste de saldo, Saldo de apertura | No transaction, only the balance that day, from **Saldo**.                                                                |

- **Saldo** gives the daily balance on every row.
- An account that only ever appears as a transfer destination is created too.
- Each amount's currency comes from its symbol. The Columns step lists every
  symbol found under **Currencies**, each with a currency to confirm: `€` is EUR,
  `£` is GBP, and `$` is your own currency when that is a dollar or a peso, USD
  otherwise. An account takes the currency of its rows.
- A row with no description takes its category's name, or failing that its type.
- Money Pro has no transaction ID, so a second import of the same export relies
  on the date, amount and description to skip what is already there.
- The currencies you pick are not remembered: a later import asks again.

![The Currencies card of the columns step, with each currency symbol of a Money Pro export and the currency it is read as](/docs/documentation/full-import-money-pro-currencies.png)

## After the import

- **Transactions without a category.** On the paid plan, and if you have agreed
  to AI categorization, the AI categorizes them. While you are still setting up your
  account, the setup's own AI step takes care of them. Otherwise they wait for
  you in Transactions.
- **Automation rules** run on what arrives, but never replace a category the file
  brought.
- **Duplicates.** Importing the same file again creates nothing new: a row is
  skipped when its transaction ID, or its date, amount and description, match a
  transaction the account already had. Two identical rows inside the same file
  are both kept, as two real payments.
- **Balances** are only imported when the file has a balance column, and only for
  the accounts with values in it. In an account you already had, they fill the
  days that had no balance and never overwrite one you entered.

## Undo an import

Every import is listed in **Settings → Import from another app**, with an
**Undo** button.

Undoing removes everything the import created: the accounts, with all their
transactions and balances, including anything you added to them afterwards; the
categories and banks; and the transactions and balances it added to accounts you
already had. Your own accounts stay. It runs in the background, and the list
shows "Undoing…" until it finishes.

Transactions you filed by hand under one of those categories since the import
stay, without a category. A bank the import created stays if you have put
another account in it.

An imported account that you have since connected to your bank stays, without
the imported transactions. What **Start from scratch** deleted before the
import cannot be brought back.

## FAQ

### How is this different from importing transactions?

[Import transactions](/documentation/transactions/import) brings one bank
statement into one account, and is always available. The full import reads a
whole export with many accounts, creates the accounts and categories, and is
open during your first days.

### My file has no account column. Can I still use it?

Yes. Choose **All rows are one account** in the Account field and everything
goes into one account named after the file. For several accounts, import one
file per account.

### My export came in several files. Do I import them one by one?

No. Pick them all in the File step, or add them with **Add another file**. As
long as they have the same columns, they are read and imported as one export.

### What is not imported?

Only the columns you map come in. Budgets, rules, attachments and anything else
that is not a transaction stay in the other app.

### My 15 days are over. Can I still import?

Write to us and we can open the full import for your account. Bank statements
can be imported at any time with [Import transactions](/documentation/transactions/import).

### Can I import a newer export later?

Yes, while the full import is open to you. Transactions you already imported are
skipped, so only the new ones come in.
