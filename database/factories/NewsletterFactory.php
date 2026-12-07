<?php

namespace Database\Factories;

use App\Enums\NewsletterStatus;
use App\Models\Newsletter;
use Illuminate\Database\Eloquent\Factories\Factory;

/**
 * @extends Factory<Newsletter>
 */
class NewsletterFactory extends Factory
{
    /**
     * Define the model's default state.
     *
     * @return array<string, mixed>
     */
    public function definition(): array
    {
        return [
            'subject_es' => 'Novedades de Whisper Money',
            'subject_en' => 'News from Whisper Money',
            'preheader_es' => 'Lo nuevo de este mes',
            'preheader_en' => "What's new this month",
            'body_es' => "Hola {name},\n\nEste mes hemos lanzado **algo nuevo**.",
            'body_en' => "Hi {name},\n\nThis month we shipped **something new**.",
            'sender' => 'hi',
            'status' => NewsletterStatus::Draft,
        ];
    }

    public function scheduled(?\DateTimeInterface $at = null): static
    {
        return $this->state(fn (array $attributes) => [
            'status' => NewsletterStatus::Scheduled,
            'scheduled_at' => $at ?? now()->addDay(),
        ]);
    }

    public function sending(): static
    {
        return $this->state(fn (array $attributes) => [
            'status' => NewsletterStatus::Sending,
        ]);
    }

    public function sent(): static
    {
        return $this->state(fn (array $attributes) => [
            'status' => NewsletterStatus::Sent,
            'sent_at' => now(),
        ]);
    }
}
