//! The files, written as Wayfinder's `GenerateCommand` and its templates write them.

use std::collections::BTreeMap;

use indexmap::IndexMap;
use laravel::prelude::*;

use super::routes::{Parameter, Route};

/// Wayfinder's own helpers, which every generated file imports.
const HELPERS: &str = include_str!("../../../resources/wayfinder/index.ts");

/// `TypeScript::RESERVED_KEYWORDS`.
const RESERVED: [&str; 46] = [
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

/// The content of every file, by its path under `resources/js`.
#[must_use]
pub fn generate(routes: &[Route], with_form: bool) -> BTreeMap<String, String> {
    let mut files = BTreeMap::from([("wayfinder/index.ts".to_owned(), HELPERS.to_owned())]);

    let mut actions = Directory::new("actions", with_form);
    let controllers = group_by(routes, |route| {
        route.controller.as_ref().map(|class| class.replace('\\', "."))
    });
    actions.write_barrels(&Tree::of(controllers.keys()), "");
    for (namespace, routes) in &controllers {
        actions.write_controller(namespace, routes);
    }
    files.extend(actions.into_files());

    let mut named = Directory::new("routes", with_form);
    let names = group_by(routes, |route| route.name.clone());
    for (name, routes) in &names {
        named.write_named(name, routes);
    }
    named.write_barrels(&Tree::of(names.keys()), "");
    files.extend(named.into_files());

    files
}

fn group_by(routes: &[Route], key: impl Fn(&Route) -> Option<String>) -> IndexMap<String, Vec<&Route>> {
    let mut groups = IndexMap::<_, Vec<_>>::new();
    for route in routes {
        if let Some(key) = key(route) {
            groups.entry(key).or_default().push(route);
        }
    }

    groups
}

/// The dotted names as directories, PHP's `Collection::undot()`: of a name and a longer one that
/// starts with it (`login` and `login.store`), the last one listed wins.
#[derive(Default)]
struct Tree(IndexMap<String, Option<Self>>);

impl Tree {
    fn of<'a>(names: impl Iterator<Item = &'a String>) -> Self {
        let mut root = Self::default();
        for name in names {
            let mut segments = name.split('.').collect::<Vec<_>>();
            let leaf = segments.pop().unwrap_or_default();
            let mut tree = &mut root;
            for segment in segments {
                tree = tree
                    .0
                    .entry(segment.to_owned())
                    .or_default()
                    .get_or_insert_with(Self::default);
            }
            tree.0.insert(leaf.to_owned(), None);
        }

        root
    }
}

#[derive(Default)]
struct File {
    /// How the file reaches `wayfinder/`, and what it takes from it.
    helpers: Option<(String, Vec<&'static str>)>,
    blocks: Vec<String>,
}

/// One of the two directories of generated files.
struct Directory {
    name: &'static str,
    with_form: bool,
    files: BTreeMap<String, File>,
}

impl Directory {
    const fn new(name: &'static str, with_form: bool) -> Self {
        Self {
            name,
            with_form,
            files: BTreeMap::new(),
        }
    }

    fn file(&mut self, path: &str) -> &mut File {
        self.files.entry(path.to_owned()).or_default()
    }

    fn append(&mut self, path: &str, block: String) {
        let blocks = &mut self.file(path).blocks;
        if !blocks.contains(&block) {
            blocks.push(block);
        }
    }

    fn into_files(self) -> impl Iterator<Item = (String, String)> {
        self.files.into_iter().map(move |(path, file)| {
            // The blocks bring their own blank lines: never two in a row.
            let mut content = file.blocks.join("\n").replace("\n\n\n", "\n\n");
            if let Some((from, names)) = file.helpers {
                content = format!("import {{ {} }} from '{from}'\n{content}", names.join(", "));
            }

            (format!("{}/{path}.ts", self.name), content)
        })
    }

    fn import_helpers(&mut self, path: &str, namespace: &str, routes: &[&Route]) {
        let mut names = vec!["queryParams", "type RouteQueryOptions", "type RouteDefinition"];
        if self.with_form {
            names.push("type RouteFormDefinition");
        }
        if routes.iter().any(|route| !route.parameters.is_empty()) {
            names.push("applyUrlDefaults");
        }

        let from = format!(".{}/wayfinder", "/..".repeat(namespace.split('.').count()));
        let (_, imported) = self.file(path).helpers.get_or_insert_with(|| (from, Vec::new()));
        for name in names {
            if !imported.contains(&name) {
                imported.push(name);
            }
        }
    }

    fn write_named(&mut self, name: &str, routes: &[&Route]) {
        let mut segments = name.split('.').collect::<Vec<_>>();
        let method = safe_name(segments.pop().unwrap_or_default());
        segments.push("index");
        let path = segments.join("/");

        self.import_helpers(&path, name, routes);
        for route in routes {
            let function = Function {
                route,
                name: method.clone(),
                exported: true,
            };
            self.append(&path, function.render(self.with_form));
        }
    }

    fn write_controller(&mut self, namespace: &str, routes: &[&Route]) {
        let path = namespace.replace('.', "/");
        let class = namespace.rsplit('.').next().unwrap_or(namespace);
        self.import_helpers(&path, namespace, routes);

        let mut by_method = IndexMap::<_, Vec<&Route>>::new();
        for route in routes {
            by_method.entry(route.action.as_deref()).or_default().push(route);
        }
        for (action, routes) in &by_method {
            // An invokable controller is the default export, under its class's name.
            let exported = action.is_some();
            let name = safe_name(action.unwrap_or(class));
            let block = match routes.as_slice() {
                [route] => Function { route, name, exported }.render(self.with_form),
                routes => dictionary(routes, action.unwrap_or(class), &name, exported, self.with_form),
            };
            self.append(&path, block);
        }

        let methods = by_method.keys().flatten().collect::<Vec<_>>();
        let (default, properties) = if by_method.contains_key(&None) {
            let default = safe_name(class);
            let properties = methods
                .iter()
                .map(|method| format!("{default}.{0} = {0}", safe_name(method)))
                .collect::<Vec<_>>();
            (default, properties.join("\n"))
        } else {
            let names = methods.iter().map(|method| safe_name(method));
            let reserved = methods
                .iter()
                .filter(|method| safe_name(method) != ***method)
                .map(|method| format!("{method}: {}", safe_name(method)));
            let properties = names.chain(reserved).collect::<Vec<_>>().join(", ");
            (class.to_owned(), format!("const {class} = {{ {properties} }}"))
        };
        let separator = if properties.is_empty() { "" } else { "\n" };
        self.append(&path, format!("{properties}{separator}\nexport default {default}"));
    }

    /// The `index.ts` of each directory, which exports what it holds as one object.
    fn write_barrels(&mut self, tree: &Tree, parent: &str) {
        for (name, children) in &tree.0 {
            if let Some(children) = children {
                let directory = if parent.is_empty() {
                    name.clone()
                } else {
                    format!("{parent}/{name}")
                };
                self.write_barrel(children, &directory, name);
                self.write_barrels(children, &directory);
            }
        }
    }

    fn write_barrel(&mut self, children: &Tree, directory: &str, name: &str) {
        let path = format!("{directory}/index");
        let has_functions = self.files.contains_key(&path);
        let mut imports = Vec::new();
        let mut entries = Vec::new();
        let mut taken = Vec::new();

        for (child, grandchildren) in &children.0 {
            let method = safe_name(child);
            let mut import = method.clone();
            // A name for the directory apart from the function's of the same name.
            if grandchildren.is_some() {
                let declaration = format!("const {method} =");
                for _ in self
                    .file(&path)
                    .blocks
                    .iter()
                    .filter(|block| block.contains(&declaration))
                {
                    import += &hash(&import)[..6].upper_first();
                }
            }

            if grandchildren.is_some() || (!has_functions && child != "index") {
                // `./index` would be this file.
                let from = if child == "index" { "index/index" } else { child };
                imports.push(format!("import {import} from './{from}'"));
            }
            let key = if child.contains('-') {
                child.camel()
            } else {
                child.clone()
            };
            entries.push(format!("    {key}: Object.assign({method}, {import}),"));
            taken.extend([method, import]);
        }

        let mut export = safe_name(name);
        if taken.contains(&export) {
            let base = format!("{export}Namespace");
            export.clone_from(&base);
            for suffix in 2.. {
                if !taken.contains(&export) {
                    break;
                }
                export = format!("{base}{suffix}");
            }
        }

        if !imports.is_empty() {
            self.file(&path).blocks.insert(0, imports.join("\n"));
        }
        self.append(
            &path,
            format!(
                "\nconst {export} = {{\n{}\n}}\n\nexport default {export}",
                entries.join("\n")
            ),
        );
    }
}

/// The functions that write one route's URL, with a variant for each method.
struct Function<'a> {
    route: &'a Route,
    name: String,
    exported: bool,
}

impl Function<'_> {
    fn render(&self, with_form: bool) -> String {
        let Self { route, name, exported } = self;
        let docblock = docblock(route);
        let arguments = arguments(&route.parameters);
        let passed = if route.parameters.is_empty() { "" } else { "args, " };
        let first = &route.methods[0];
        let methods = route
            .methods
            .iter()
            .map(|method| format!("\"{method}\""))
            .collect::<Vec<_>>()
            .join(",");
        let export = if *exported { "export " } else { "" };
        let definition = |method: &str| {
            format!(
                "({arguments}): RouteDefinition<'{method}'> => ({{\n    url: {name}.url({passed}options),\n    method: '{method}',\n}})\n"
            )
        };

        let mut code = format!(
            "{docblock}{export}const {name} = {}\n{name}.definition = {{\n    methods: [{methods}],\n    url: '{}',\n}} satisfies RouteDefinition<[{methods}]>\n\n{docblock}{name}.url = ({arguments}) => {{\n{}}}\n",
            definition(first),
            route.uri,
            self.url_body(),
        );
        for method in &route.methods {
            code += &format!("\n{docblock}{name}.{method} = {}", definition(method));
        }

        if with_form {
            let form = |method: &str| {
                let safe = form_method(method);
                let options = if safe == method {
                    "options".to_owned()
                } else {
                    format!(
                        "{{\n        [options?.mergeQuery ? 'mergeQuery' : 'query']: {{\n            _method: '{}',\n            ...(options?.query ?? options?.mergeQuery ?? {{}}),\n        }}\n    }}",
                        method.to_uppercase()
                    )
                };
                format!(
                    "({arguments}): RouteFormDefinition<'{safe}'> => ({{\n    action: {name}.url({passed}{options}),\n    method: '{safe}',\n}})\n"
                )
            };

            code += &format!("\n{docblock}const {name}Form = {}", form(first));
            for method in &route.methods {
                code += &format!("\n{docblock}{name}Form.{method} = {}", form(method));
            }
            code += &format!("\n{name}.form = {name}Form\n");
        }

        code
    }

    fn url_body(&self) -> String {
        let name = &self.name;
        let parameters = &self.route.parameters;
        if parameters.is_empty() {
            return format!("    return {name}.definition.url + queryParams(options)\n");
        }

        let mut body = String::new();
        if let [parameter] = parameters.as_slice() {
            let only = &parameter.name;
            body += &format!(
                "    if (typeof args === 'string' || typeof args === 'number') {{\n        args = {{ {only}: args }}\n    }}\n\n"
            );
            if let Some((key, _)) = &parameter.key {
                body += &format!(
                    "    if (typeof args === 'object' && !Array.isArray(args) && '{key}' in args) {{\n        args = {{ {only}: args.{key} }}\n    }}\n\n"
                );
            }
        }

        body += "    if (Array.isArray(args)) {\n        args = {\n";
        for (index, parameter) in parameters.iter().enumerate() {
            body += &format!("            {}: args[{index}],\n", parameter.name);
        }
        body += "        }\n    }\n\n    args = applyUrlDefaults(args)\n\n    const parsedArgs = {\n";
        for Parameter { name, key } in parameters {
            body += &match key {
                Some((key, _)) => format!(
                    "        {name}: typeof args.{name} === 'object'\n        ? args.{name}.{key}\n        : args.{name},\n"
                ),
                None => format!("        {name}: args.{name},\n"),
            };
        }
        body += &format!("    }}\n\n    return {name}.definition.url\n");
        for Parameter { name, .. } in parameters {
            body += &format!("            .replace('{{{name}}}', parsedArgs.{name}.toString())\n");
        }

        body + "            .replace(/\\/+$/, '') + queryParams(options)\n"
    }
}

/// The routes that share a controller's method, as an object keyed by URI.
fn dictionary(routes: &[&Route], original: &str, name: &str, exported: bool, with_form: bool) -> String {
    let mut code = String::new();
    let mut entries = String::new();
    for route in routes {
        let shared = routes.iter().filter(|other| other.uri == route.uri).count() > 1;
        let key = if shared {
            let methods = route
                .methods
                .iter()
                .filter(|method| *method != "head")
                .map(String::as_str)
                .collect::<Vec<_>>();
            format!("'{} {}'", methods.join("|"), route.uri)
        } else {
            format!("'{}'", route.uri)
        };
        let function = Function {
            route,
            name: format!("{name}{}", hash(&key)),
            exported: false,
        };

        code += &function.render(with_form);
        entries += &format!("    {key}: {},\n", function.name);
    }
    let controller = routes[0].controller.as_deref().unwrap_or_default();
    let export = if exported { "export " } else { "" };

    format!(
        "{code}\n/**\n* Multiple routes resolve to \\{controller}::{original}, so this export is a\n* dictionary keyed by URI rather than a callable, with the verbs prefixed where two routes share a URI.\n* Call a specific route with `{name}['<key>'](...)`, or import the route by name from your\n* generated `routes/` directory.\n*/\n{export}const {name} = {{\n{entries}}}\n"
    )
}

fn docblock(route: &Route) -> String {
    let see = route
        .handler
        .as_ref()
        .map(|handler| format!("* @see {handler}\n"))
        .unwrap_or_default();

    format!("/**\n{see}* @route '{}'\n*/\n", route.uri)
}

/// What the functions of a route take: its parameters as an object, a tuple or, when there is only
/// one, on its own; and the options.
fn arguments(parameters: &[Parameter]) -> String {
    if parameters.is_empty() {
        return "options?: RouteQueryOptions".to_owned();
    }

    let types = parameters
        .iter()
        .map(|parameter| match &parameter.key {
            Some((key, key_type)) => format!("{key_type} | {{ {key}: {key_type} }}"),
            None => "string | number".to_owned(),
        })
        .collect::<Vec<_>>();
    let list = |name: fn(&Parameter) -> String| {
        parameters
            .iter()
            .zip(&types)
            .map(|(parameter, types)| format!("{}: {types}", name(parameter)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let fields = list(|parameter| parameter.name.clone());
    // A tuple's labels can't be keywords; an object's can.
    let labels = list(|parameter| safe(&parameter.name, "Param"));
    let alone = match types.as_slice() {
        [types] => format!(" | {types}"),
        _ => String::new(),
    };

    format!("args: {{ {fields} }} | [{labels} ]{alone}, options?: RouteQueryOptions")
}

/// The method an HTML form sends: the others travel in `_method`.
fn form_method(method: &str) -> &'static str {
    match method {
        "get" | "head" | "options" => "get",
        _ => "post",
    }
}

/// The name of a function: one JavaScript takes for a variable.
fn safe_name(name: &str) -> String {
    safe(name, "Method")
}

/// `TypeScript::safeMethod()`, for names that are words: it doesn't mend one that starts with a digit.
fn safe(name: &str, suffix: &str) -> String {
    let name = if name.contains('-') {
        name.camel()
    } else {
        name.to_owned()
    };

    if RESERVED.contains(&name.as_str()) {
        name + suffix
    } else {
        name
    }
}

fn hash(text: &str) -> String {
    format!("{:032x}", twox_hash::XxHash3_128::oneshot(text.as_bytes()))
}
