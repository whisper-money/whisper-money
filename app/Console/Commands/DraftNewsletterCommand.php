<?php

namespace App\Console\Commands;

use App\Enums\NewsletterStatus;
use App\Http\Requests\SaveNewsletterRequest;
use App\Models\Newsletter;
use Illuminate\Console\Command;
use Illuminate\Support\Facades\Validator;
use JsonException;

/**
 * Writes a newsletter draft from JSON, so one can be prepared without the
 * admin screen. It only ever creates or edits drafts: sending and scheduling
 * stay in /admin/newsletters, behind the admin's confirmation.
 */
class DraftNewsletterCommand extends Command
{
    protected $signature = 'newsletters:draft
        {path=- : JSON file with subject_es, subject_en, preheader_es, preheader_en, body_es, body_en and sender; "-" reads it from stdin}
        {--id= : Update this draft instead of creating a new one}';

    protected $description = 'Create or update a newsletter draft from JSON (never sends or schedules it)';

    public function handle(): int
    {
        $input = $this->readInput();

        if ($input === null) {
            return self::FAILURE;
        }

        $validator = Validator::make(
            [...['sender' => config('mail.newsletter_default_sender')], ...$input],
            SaveNewsletterRequest::fieldRules(required: true),
        );

        if ($validator->fails()) {
            foreach ($validator->errors()->all() as $error) {
                $this->error($error);
            }

            return self::FAILURE;
        }

        $newsletter = $this->save($validator->validated());

        if ($newsletter === null) {
            $this->error('Only an existing draft can be updated.');

            return self::FAILURE;
        }

        $this->info(($this->option('id') ? 'Updated' : 'Created')." draft {$newsletter->id}: {$newsletter->subject_es}");
        $this->line(route('admin.newsletters.show', $newsletter));

        return self::SUCCESS;
    }

    /**
     * @return array<string, mixed>|null
     */
    private function readInput(): ?array
    {
        $path = (string) $this->argument('path');
        $json = @file_get_contents($path === '-' ? 'php://stdin' : $path);

        if ($json === false) {
            $this->error("Cannot read {$path}.");

            return null;
        }

        try {
            $input = json_decode($json, true, flags: JSON_THROW_ON_ERROR);
        } catch (JsonException $exception) {
            $this->error("Invalid JSON: {$exception->getMessage()}");

            return null;
        }

        if (! is_array($input) || array_is_list($input)) {
            $this->error('The JSON must be an object.');

            return null;
        }

        return $input;
    }

    /**
     * @param  array<string, mixed>  $attributes
     */
    private function save(array $attributes): ?Newsletter
    {
        $id = $this->option('id');

        if (! $id) {
            return Newsletter::query()->create($attributes);
        }

        $updated = Newsletter::query()
            ->whereKey($id)
            ->where('status', NewsletterStatus::Draft)
            ->update($attributes);

        return $updated === 0 ? null : Newsletter::query()->find($id);
    }
}
