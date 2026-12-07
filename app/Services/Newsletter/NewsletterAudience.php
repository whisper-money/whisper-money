<?php

namespace App\Services\Newsletter;

use App\Jobs\SendNewsletterJob;
use App\Models\Newsletter;
use App\Models\SuppressedEmailAddress;
use App\Models\User;
use App\Models\UserSetting;
use Illuminate\Database\Eloquent\Builder;
use Illuminate\Database\Query\Builder as QueryBuilder;
use Illuminate\Support\Facades\DB;

/**
 * Who a newsletter goes to, worked out in SQL so six thousand users never load
 * into memory with a settings query each.
 *
 * The same rules {@see User::canReceiveEmails()} and
 * {@see User::wantsMarketingEmails()} apply one user at a time: not deleted
 * (the soft-delete scope), not on the SES suppression list, and "Product news
 * and offers" not switched off (no settings row counts as on). The shared
 * accounts (demo, press and the app-store reviewer) are left out, since nobody
 * reads their inbox. The reviewer is added here rather than to
 * {@see User::sharedAccountEmails()}, which `email:update` also uses. {@see SendNewsletterJob} checks the per-user
 * rules again right before sending, for whoever changed their mind meanwhile.
 */
class NewsletterAudience
{
    /** @return Builder<User> */
    public function query(): Builder
    {
        return User::query()
            ->excludingSharedAccounts()
            ->whereNot('users.email', (string) config('app.review.email'))
            ->whereNotExists(fn (QueryBuilder $query) => $query->select(DB::raw(1))
                ->from((new UserSetting)->getTable())
                ->whereColumn('user_settings.user_id', 'users.id')
                ->where('user_settings.notify_marketing', false))
            ->whereNotExists(fn (QueryBuilder $query) => $query->select(DB::raw(1))
                ->from((new SuppressedEmailAddress)->getTable())
                ->whereColumn('suppressed_email_addresses.email', DB::raw('LOWER(users.email)')));
    }

    /**
     * How many readers each language version would go to right now, for the
     * admin's confirmation step.
     *
     * @return array{es: int, en: int}
     */
    public function countByLocale(): array
    {
        $counts = ['es' => 0, 'en' => 0];

        $this->query()
            ->toBase()
            ->selectRaw('users.locale as locale, count(*) as aggregate')
            ->groupBy('users.locale')
            ->get()
            ->each(function (object $row) use (&$counts): void {
                $counts[Newsletter::localeFor($row->locale)] += (int) $row->aggregate;
            });

        return $counts;
    }
}
