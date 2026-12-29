// @generated automatically by Diesel CLI.

diesel::table! {
    kinds (id) {
        id -> Int8,
        name -> Citext,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    place_kinds (place_id, kind_id) {
        place_id -> Int8,
        kind_id -> Int8,
    }
}

diesel::table! {
    places (id) {
        id -> Int8,
        name -> Citext,
        address -> Nullable<Text>,
        lat -> Nullable<Float8>,
        lon -> Nullable<Float8>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    tags (id) {
        id -> Int8,
        name -> Citext,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    todo_tags (todo_id, tag_id) {
        todo_id -> Int8,
        tag_id -> Int8,
    }
}

diesel::table! {
    todos (id) {
        id -> Int8,
        title -> Text,
        done -> Bool,
        position -> Int8,
        due -> Nullable<Date>,
        place_id -> Nullable<Int8>,
        kind_id -> Nullable<Int8>,
        parent_id -> Nullable<Int8>,
        repeat_every -> Nullable<Int8>,
        repeat_unit -> Nullable<Text>,
        repeat_from -> Nullable<Text>,
        series_id -> Nullable<Int8>,
        done_on -> Nullable<Date>,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    view_tags (view_id, tag_id) {
        view_id -> Int8,
        tag_id -> Int8,
    }
}

diesel::table! {
    views (id) {
        id -> Int8,
        name -> Citext,
        due -> Text,
        done -> Text,
        created_at -> Timestamptz,
    }
}

diesel::joinable!(place_kinds -> kinds (kind_id));
diesel::joinable!(place_kinds -> places (place_id));
diesel::joinable!(todo_tags -> tags (tag_id));
diesel::joinable!(todo_tags -> todos (todo_id));
diesel::joinable!(todos -> kinds (kind_id));
diesel::joinable!(todos -> places (place_id));
diesel::joinable!(view_tags -> tags (tag_id));
diesel::joinable!(view_tags -> views (view_id));

diesel::allow_tables_to_appear_in_same_query!(
    kinds,
    place_kinds,
    places,
    tags,
    todo_tags,
    todos,
    view_tags,
    views,
);
