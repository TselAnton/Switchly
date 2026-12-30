use switchly_rules::display::*;
fn tile(peer: &str, id: &str, x: i32, y: i32, w: i32, h: i32) -> Tile {
    Tile {
        peer: peer.into(),
        id: id.into(),
        area: Rect { x, y, w, h },
        native: Rect { x: -w, y: -h, w, h },
    }
}
#[test]
fn edges_clamp_both_ways_and_do_not_use_hidden_screens() {
    let a = tile("book", "A", 0, 0, 900, 1440);
    let b = tile("book", "B", 900, 180, 1920, 1080);
    let c = tile("pc", "C", 2820, 0, 900, 1440);
    let t = [a, b, c];
    for (y, expected) in [(50, 180), (700, 700), (1360, 1259)] {
        assert_eq!(step(&t, 0, (900, y), false), (1, (900, expected)));
        assert_eq!(step(&t, 2, (2819, y), false), (1, (2819, expected)));
    }
    assert_eq!(step(&t, 1, (899, 700), false), (0, (899, 700)));
    assert_eq!(step(&t, 1, (2820, 700), false), (2, (2820, 700)));
    assert_eq!(t[1].native_point((900, 180)), (-1920, -1080));
}
#[test]
fn corner_alone_is_not_a_side_and_nearest_of_two_wins() {
    let t = [
        tile("a", "1", 0, 0, 10, 20),
        tile("b", "2", 10, 0, 5, 10),
        tile("c", "3", 10, 10, 5, 10),
    ];
    assert_eq!(step(&t, 0, (10, 19), false), (2, (10, 19)));
    assert_eq!(step(&t, 1, (11, 10), false), (2, (11, 10)));
    assert_eq!(step(&t, 2, (11, 9), false), (1, (11, 9)));
    let diagonal = [t[1].clone(), tile("a", "4", 0, 10, 10, 10)];
    assert_eq!(step(&diagonal, 0, (9, 9), false), (0, (10, 9)));
}

#[test]
fn drag_allows_local_edges_only() {
    let t = [
        tile("a", "1", 0, 0, 10, 20),
        tile("a", "2", 10, 0, 5, 10),
        tile("b", "3", 15, 0, 5, 10),
    ];
    assert_eq!(step(&t, 0, (10, 5), true), (1, (10, 5)));
    assert_eq!(step(&t, 1, (15, 5), true), (1, (14, 5)));
}
