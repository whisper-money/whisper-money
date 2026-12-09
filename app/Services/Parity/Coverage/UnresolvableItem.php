<?php

namespace App\Services\Parity\Coverage;

use RuntimeException;

/**
 * An inventory item points to code that is not there any more (a class, a
 * method, a closure, a render call): the inventory is stale.
 */
final class UnresolvableItem extends RuntimeException {}
