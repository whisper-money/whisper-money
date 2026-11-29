<?php

namespace Database\Factories;

use App\Models\ForecastRecurringView;
use App\Models\User;
use Illuminate\Database\Eloquent\Factories\Factory;

/**
 * @extends Factory<ForecastRecurringView>
 */
class ForecastRecurringViewFactory extends Factory
{
    /**
     * Define the model's default state.
     *
     * @return array<string, mixed>
     */
    public function definition(): array
    {
        return [
            'user_id' => User::factory(),
            'charge_key' => sha1(fake()->unique()->uuid()),
            'seen_at' => now(),
        ];
    }
}
