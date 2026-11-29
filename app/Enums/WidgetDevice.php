<?php

namespace App\Enums;

/**
 * Where a dashboard is looked at: the same widget is drawn in a cell of the
 * desktop grid and, one under another, on a phone.
 */
enum WidgetDevice: string
{
    case Desktop = 'desktop';
    case Phone = 'phone';
}
