import { Category, CATEGORY_MAX_DEPTH } from '@/types/category';
import { UUID } from '@/types/uuid';

export interface CategoryNode extends Category {
    depth: number;
    children: CategoryNode[];
}

/**
 * Whether a category at this depth (0 = top level) still leaves room for a
 * level of children below it.
 */
export function canHaveSubcategories(depth: number): boolean {
    return depth < CATEGORY_MAX_DEPTH - 1;
}

const compareByName = (a: Category, b: Category): number =>
    a.name.localeCompare(b.name);

/**
 * Build a nested tree from a flat list of categories. Siblings are sorted with
 * `compare` at every level (defaults to name), so children always stay grouped
 * under their parent regardless of the chosen order. Orphans (a parent that is
 * missing from the list) are treated as roots so nothing silently disappears.
 */
export function buildCategoryTree(
    categories: Category[],
    compare: (a: Category, b: Category) => number = compareByName,
): CategoryNode[] {
    const byId = new Map<UUID, CategoryNode>();
    for (const category of categories) {
        byId.set(category.id, { ...category, depth: 0, children: [] });
    }

    const roots: CategoryNode[] = [];
    for (const node of byId.values()) {
        const parent =
            node.parent_id != null ? byId.get(node.parent_id) : undefined;
        if (parent) {
            parent.children.push(node);
        } else {
            roots.push(node);
        }
    }

    const sortAndDepth = (nodes: CategoryNode[], depth: number) => {
        nodes.sort(compare);
        for (const node of nodes) {
            node.depth = depth;
            sortAndDepth(node.children, depth + 1);
        }
    };
    sortAndDepth(roots, 0);

    return roots;
}

/**
 * Flatten a tree back into a list in depth-first display order, carrying the
 * computed depth so callers can indent rows.
 */
export function flattenCategoryTree(nodes: CategoryNode[]): CategoryNode[] {
    const flat: CategoryNode[] = [];
    const walk = (list: CategoryNode[]) => {
        for (const node of list) {
            flat.push(node);
            walk(node.children);
        }
    };
    walk(nodes);

    return flat;
}

/**
 * All descendant ids of a category (excluding itself), resolved from a flat
 * list via a parent index.
 */
export function getDescendantIds(
    categoryId: UUID,
    categories: Category[],
): UUID[] {
    const childrenByParent = new Map<UUID, UUID[]>();
    for (const category of categories) {
        if (category.parent_id == null) {
            continue;
        }
        const siblings = childrenByParent.get(category.parent_id) ?? [];
        siblings.push(category.id);
        childrenByParent.set(category.parent_id, siblings);
    }

    const result: UUID[] = [];
    const stack = [...(childrenByParent.get(categoryId) ?? [])];
    while (stack.length > 0) {
        const id = stack.pop()!;
        result.push(id);
        stack.push(...(childrenByParent.get(id) ?? []));
    }

    return result;
}

export interface CategoryGroup<T extends CategoryNode> {
    /** The parent heading the group, or null for the group of loose categories. */
    parent: T | null;
    /** The rows under it in display order, the parent itself first. */
    categories: T[];
}

/**
 * Split rows already in display order (see {@link flattenCategoryTree}) into
 * one group per top-level category that has subcategories, then one last group
 * of the top-level categories that have none. A parent counts as one by its
 * full tree, so a search that leaves it alone still files it under its own
 * heading.
 */
export function groupCategoryTree<T extends CategoryNode>(
    rows: T[],
): CategoryGroup<T>[] {
    const groups: CategoryGroup<T>[] = [];
    const loose: T[] = [];
    let current: CategoryGroup<T> | null = null;

    for (const row of rows) {
        if (row.depth > 0 && current) {
            current.categories.push(row);
            continue;
        }

        if (row.children.length === 0) {
            current = null;
            loose.push(row);
            continue;
        }

        current = { parent: row, categories: [row] };
        groups.push(current);
    }

    if (loose.length > 0) {
        groups.push({ parent: null, categories: loose });
    }

    return groups;
}

export type CategorySelectionState = 'checked' | 'indeterminate' | 'unchecked';

/**
 * How to read a tree item: its id, its parent's id and the label searched on.
 */
export interface TreeAccessors<T> {
    id: (item: T) => UUID;
    parentId: (item: T) => UUID | null | undefined;
    label: (item: T) => string;
}

const categoryAccessors: TreeAccessors<Category> = {
    id: (category) => category.id,
    parentId: (category) => category.parent_id,
    label: (category) => category.name,
};

interface TreeIndex {
    parentOf: Map<UUID, UUID | null>;
    childrenOf: Map<UUID, UUID[]>;
}

function indexTree<T>(
    items: T[],
    { id, parentId }: TreeAccessors<T>,
): TreeIndex {
    const parentOf = new Map<UUID, UUID | null>();
    const childrenOf = new Map<UUID, UUID[]>();
    for (const item of items) {
        const parent = parentId(item) ?? null;
        parentOf.set(id(item), parent);
        if (parent != null) {
            const siblings = childrenOf.get(parent) ?? [];
            siblings.push(id(item));
            childrenOf.set(parent, siblings);
        }
    }

    return { parentOf, childrenOf };
}

function collectDescendants(id: UUID, childrenOf: Map<UUID, UUID[]>): UUID[] {
    // Tracks visited ids so a corrupt parent cycle can't loop forever.
    const seen = new Set<UUID>([id]);
    const result: UUID[] = [];
    const stack = [...(childrenOf.get(id) ?? [])];
    while (stack.length > 0) {
        const current = stack.pop()!;
        if (seen.has(current)) {
            continue;
        }
        seen.add(current);
        result.push(current);
        stack.push(...(childrenOf.get(current) ?? []));
    }

    return result;
}

const labelMatches = (label: string, needle: string) =>
    label.toLowerCase().includes(needle);

/**
 * Tree-aware search over items already in display order. An item stays visible
 * when its label matches, when it is an ancestor of a match (so a matching
 * child keeps its parent for context) or when it is a descendant of a match (so
 * searching a parent also lists its subcategories). The input order is kept.
 *
 * `withAncestors: false` drops the ancestors kept only for context, for a list
 * that names each row's parent itself.
 */
export function searchTree<T>(
    items: T[],
    query: string,
    accessors: TreeAccessors<T>,
    { withAncestors = true }: { withAncestors?: boolean } = {},
): T[] {
    const needle = query.trim().toLowerCase();
    if (!needle) {
        return items;
    }

    const { parentOf, childrenOf } = indexTree(items, accessors);
    const visible = new Set<UUID>();
    for (const item of items) {
        if (!labelMatches(accessors.label(item), needle)) {
            continue;
        }
        const id = accessors.id(item);
        visible.add(id);

        let ancestor = withAncestors ? parentOf.get(id) : null;
        let guard = 0;
        while (ancestor != null && guard++ < 10) {
            visible.add(ancestor);
            ancestor = parentOf.get(ancestor);
        }

        for (const descendant of collectDescendants(id, childrenOf)) {
            visible.add(descendant);
        }
    }

    return items.filter((item) => visible.has(accessors.id(item)));
}

/**
 * The first item whose own label matches the search, leaving out the ancestors
 * and descendants {@link searchTree} lists with it. None for a blank search.
 */
export function findFirstMatch<T>(
    items: T[],
    query: string,
    { label }: Pick<TreeAccessors<T>, 'label'>,
): T | undefined {
    const needle = query.trim().toLowerCase();

    return needle
        ? items.find((item) => labelMatches(label(item), needle))
        : undefined;
}

/**
 * {@link findFirstMatch} for categories, matching on the category name.
 */
export function findFirstCategoryMatch<T extends Category>(
    categories: T[],
    query: string,
): T | undefined {
    return findFirstMatch(categories, query, categoryAccessors);
}

/**
 * {@link searchTree} for categories, matching on the category name.
 */
export function searchCategoryTree<T extends Category>(
    categories: T[],
    query: string,
    options?: { withAncestors?: boolean },
): T[] {
    return searchTree(categories, query, categoryAccessors, options);
}

/**
 * Tri-state for a category in a tree multi-select: a category is checked when
 * it (or an ancestor) is in the selected set, indeterminate when only some
 * descendants are, otherwise unchecked.
 */
export function categorySelectionState(
    id: UUID,
    selected: Set<UUID>,
    categories: Category[],
): CategorySelectionState {
    const { parentOf, childrenOf } = indexTree(categories, categoryAccessors);

    let current: UUID | null | undefined = id;
    let guard = 0;
    while (current != null && guard++ < 10) {
        if (selected.has(current)) {
            return 'checked';
        }
        current = parentOf.get(current);
    }

    if (collectDescendants(id, childrenOf).some((d) => selected.has(d))) {
        return 'indeterminate';
    }

    return 'unchecked';
}

/**
 * Toggle a category in a tree multi-select selection.
 *
 * Selecting a category selects its whole subtree (one id covers it; the backend
 * expands it when filtering). Unselecting a covered child first pushes the
 * covering ancestor down into its children, so siblings stay selected while the
 * one child is removed. Selecting a child never auto-selects its parent, so
 * picking a child won't pull in the parent's directly-assigned transactions —
 * click the parent row to select the whole subtree at once.
 */
export function toggleCategorySelection(
    selected: UUID[],
    id: UUID,
    categories: Category[],
): UUID[] {
    const set = new Set(selected);
    const { parentOf, childrenOf } = indexTree(categories, categoryAccessors);

    const isChecked = categorySelectionState(id, set, categories) === 'checked';

    if (isChecked) {
        // Push every covering ancestor down to its direct children so removing
        // a single node leaves its siblings selected.
        const chain: UUID[] = [];
        let ancestor = parentOf.get(id);
        let guard = 0;
        while (ancestor != null && guard++ < 10) {
            chain.unshift(ancestor);
            ancestor = parentOf.get(ancestor);
        }
        for (const node of chain) {
            if (set.has(node)) {
                set.delete(node);
                for (const child of childrenOf.get(node) ?? []) {
                    set.add(child);
                }
            }
        }

        set.delete(id);
        for (const descendant of collectDescendants(id, childrenOf)) {
            set.delete(descendant);
        }

        return [...set];
    }

    // Select the whole subtree: one id covers it, so drop any now-redundant
    // descendants. Ancestors are left untouched so selecting a child never
    // pulls in a parent (and its directly-assigned transactions).
    for (const descendant of collectDescendants(id, childrenOf)) {
        set.delete(descendant);
    }
    set.add(id);

    return [...set];
}

/**
 * Build the "Parent > Child" display path for a category.
 */
export function getCategoryPath(
    categoryId: UUID,
    categories: Category[],
    separator = ' › ',
): string {
    const byId = new Map<UUID, Category>(categories.map((c) => [c.id, c]));
    const names: string[] = [];
    let current: Category | undefined = byId.get(categoryId);
    let guard = 0;
    while (current && guard++ < 10) {
        names.unshift(current.name);
        current =
            current.parent_id != null ? byId.get(current.parent_id) : undefined;
    }

    return names.join(separator);
}

/**
 * One column of the guide that joins subcategories to their parent: a line
 * running the full height of the row, one that stops at its middle (the row is
 * the last child), or none (an ancestor's last child is already past).
 */
export type TreeGuide = 'through' | 'end' | null;

/**
 * The guide columns of each row, for rows in display order (see
 * {@link flattenCategoryTree}): one per level above the row, outermost first,
 * so a top-level category has none and a subcategory has one.
 *
 * It needs the whole tree: a filtered list would end a branch's line at a
 * child that is not its last.
 */
export function treeGuides(rows: CategoryNode[]): TreeGuide[][] {
    const byId = new Map<UUID, CategoryNode>(rows.map((row) => [row.id, row]));
    const isLastChild = (node: CategoryNode): boolean => {
        const siblings =
            node.parent_id != null ? byId.get(node.parent_id)?.children : null;

        return !siblings || siblings[siblings.length - 1]?.id === node.id;
    };

    return rows.map((row) => {
        const guides: TreeGuide[] = [];
        let node: CategoryNode | undefined = row;
        while (node && node.depth > 0) {
            const last = isLastChild(node);
            if (node === row) {
                guides.unshift(last ? 'end' : 'through');
            } else {
                guides.unshift(last ? null : 'through');
            }
            node =
                node.parent_id != null ? byId.get(node.parent_id) : undefined;
        }

        return guides;
    });
}
