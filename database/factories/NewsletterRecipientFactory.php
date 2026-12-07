<?php

namespace Database\Factories;

use App\Enums\NewsletterRecipientStatus;
use App\Models\Newsletter;
use App\Models\NewsletterRecipient;
use App\Models\User;
use Illuminate\Database\Eloquent\Factories\Factory;
use Illuminate\Support\Str;

/**
 * @extends Factory<NewsletterRecipient>
 */
class NewsletterRecipientFactory extends Factory
{
    /**
     * Define the model's default state.
     *
     * @return array<string, mixed>
     */
    public function definition(): array
    {
        return [
            'newsletter_id' => Newsletter::factory()->sending(),
            'user_id' => User::factory(),
            'locale' => 'en',
            'status' => NewsletterRecipientStatus::Queued,
        ];
    }

    public function sent(): static
    {
        return $this->state(fn (array $attributes) => [
            'status' => NewsletterRecipientStatus::Sent,
            'sent_at' => now(),
            'ses_message_id' => (string) Str::uuid(),
        ]);
    }

    public function skipped(): static
    {
        return $this->state(fn (array $attributes) => [
            'status' => NewsletterRecipientStatus::Skipped,
        ]);
    }

    public function failed(): static
    {
        return $this->state(fn (array $attributes) => [
            'status' => NewsletterRecipientStatus::Failed,
        ]);
    }
}
