//! The set that comes with the app: common adhkar, tasbih phrases and routines.
//!
//! These are the well-known texts (Quranic verses and the often said dhikr).
//! They are a starting set, not a reviewed collection: the full hundred of
//! each is content work that needs a check against its sources, and the page
//! lets the user add their own meanwhile.

use crate::model::{Dhikr, Kind, Routine};

/// The built-in adhkar and routines.
pub fn seed() -> (Vec<Dhikr>, Vec<Routine>) {
    let mut dhikrs = Vec::new();
    let mut n = 0;
    let mut add = |dhikrs: &mut Vec<Dhikr>, text: &str, count: u32, kind: Kind| {
        n += 1;
        dhikrs.push(Dhikr { id: format!("b-d-{n}"), text: text.to_string(), count, kind, builtin: true });
        n
    };
    // --- adhkar (said in the morning / evening, or any time)
    let ayah = add(&mut dhikrs, "اللَّهُ لَا إِلَهَ إِلَّا هُوَ الْحَيُّ الْقَيُّومُ ۚ لَا تَأْخُذُهُ سِنَةٌ وَلَا نَوْمٌ ۚ لَهُ مَا فِي السَّمَاوَاتِ وَمَا فِي الْأَرْضِ ۗ مَنْ ذَا الَّذِي يَشْفَعُ عِنْدَهُ إِلَّا بِإِذْنِهِ ۚ يَعْلَمُ مَا بَيْنَ أَيْدِيهِمْ وَمَا خَلْفَهُمْ ۖ وَلَا يُحِيطُونَ بِشَيْءٍ مِنْ عِلْمِهِ إِلَّا بِمَا شَاءَ ۚ وَسِعَ كُرْسِيُّهُ السَّمَاوَاتِ وَالْأَرْضَ ۖ وَلَا يَئُودُهُ حِفْظُهُمَا ۚ وَهُوَ الْعَلِيُّ الْعَظِيمُ", 1, Kind::Dhikr);
    let _ = ayah;
    add(&mut dhikrs, "قُلْ هُوَ اللَّهُ أَحَدٌ ۝ اللَّهُ الصَّمَدُ ۝ لَمْ يَلِدْ وَلَمْ يُولَدْ ۝ وَلَمْ يَكُنْ لَهُ كُفُوًا أَحَدٌ", 3, Kind::Dhikr);
    add(&mut dhikrs, "قُلْ أَعُوذُ بِرَبِّ الْفَلَقِ ۝ مِنْ شَرِّ مَا خَلَقَ ۝ وَمِنْ شَرِّ غَاسِقٍ إِذَا وَقَبَ ۝ وَمِنْ شَرِّ النَّفَّاثَاتِ فِي الْعُقَدِ ۝ وَمِنْ شَرِّ حَاسِدٍ إِذَا حَسَدَ", 3, Kind::Dhikr);
    add(&mut dhikrs, "قُلْ أَعُوذُ بِرَبِّ النَّاسِ ۝ مَلِكِ النَّاسِ ۝ إِلَهِ النَّاسِ ۝ مِنْ شَرِّ الْوَسْوَاسِ الْخَنَّاسِ ۝ الَّذِي يُوَسْوِسُ فِي صُدُورِ النَّاسِ ۝ مِنَ الْجِنَّةِ وَالنَّاسِ", 3, Kind::Dhikr);
    add(&mut dhikrs, "أَصْبَحْنَا وَأَصْبَحَ الْمُلْكُ لِلَّهِ، وَالْحَمْدُ لِلَّهِ، لَا إِلَهَ إِلَّا اللَّهُ وَحْدَهُ لَا شَرِيكَ لَهُ، لَهُ الْمُلْكُ وَلَهُ الْحَمْدُ وَهُوَ عَلَى كُلِّ شَيْءٍ قَدِيرٌ", 1, Kind::Dhikr);
    add(&mut dhikrs, "اللَّهُمَّ أَنْتَ رَبِّي لَا إِلَهَ إِلَّا أَنْتَ، خَلَقْتَنِي وَأَنَا عَبْدُكَ، وَأَنَا عَلَى عَهْدِكَ وَوَعْدِكَ مَا اسْتَطَعْتُ، أَعُوذُ بِكَ مِنْ شَرِّ مَا صَنَعْتُ، أَبُوءُ لَكَ بِنِعْمَتِكَ عَلَيَّ، وَأَبُوءُ بِذَنْبِي فَاغْفِرْ لِي، فَإِنَّهُ لَا يَغْفِرُ الذُّنُوبَ إِلَّا أَنْتَ", 1, Kind::Dhikr);
    add(&mut dhikrs, "اللَّهُمَّ عَافِنِي فِي بَدَنِي، اللَّهُمَّ عَافِنِي فِي سَمْعِي، اللَّهُمَّ عَافِنِي فِي بَصَرِي، لَا إِلَهَ إِلَّا أَنْتَ", 3, Kind::Dhikr);
    add(&mut dhikrs, "حَسْبِيَ اللَّهُ لَا إِلَهَ إِلَّا هُوَ عَلَيْهِ تَوَكَّلْتُ وَهُوَ رَبُّ الْعَرْشِ الْعَظِيمِ", 7, Kind::Dhikr);
    add(&mut dhikrs, "بِسْمِ اللَّهِ الَّذِي لَا يَضُرُّ مَعَ اسْمِهِ شَيْءٌ فِي الْأَرْضِ وَلَا فِي السَّمَاءِ وَهُوَ السَّمِيعُ الْعَلِيمُ", 3, Kind::Dhikr);
    add(&mut dhikrs, "رَضِيتُ بِاللَّهِ رَبًّا، وَبِالْإِسْلَامِ دِينًا، وَبِمُحَمَّدٍ نَبِيًّا", 3, Kind::Dhikr);
    add(&mut dhikrs, "يَا حَيُّ يَا قَيُّومُ بِرَحْمَتِكَ أَسْتَغِيثُ، أَصْلِحْ لِي شَأْنِي كُلَّهُ، وَلَا تَكِلْنِي إِلَى نَفْسِي طَرْفَةَ عَيْنٍ", 1, Kind::Dhikr);
    add(&mut dhikrs, "اللَّهُمَّ إِنِّي أَسْأَلُكَ الْعَفْوَ وَالْعَافِيَةَ فِي الدُّنْيَا وَالْآخِرَةِ", 1, Kind::Dhikr);
    add(&mut dhikrs, "بِاسْمِكَ اللَّهُمَّ أَمُوتُ وَأَحْيَا", 1, Kind::Dhikr);
    add(&mut dhikrs, "اللَّهُمَّ قِنِي عَذَابَكَ يَوْمَ تَبْعَثُ عِبَادَكَ", 3, Kind::Dhikr);
    add(&mut dhikrs, "سُبْحَانَ اللَّهِ وَبِحَمْدِهِ", 100, Kind::Dhikr);
    add(&mut dhikrs, "سُبْحَانَ اللَّهِ وَالْحَمْدُ لِلَّهِ وَلَا إِلَهَ إِلَّا اللَّهُ وَاللَّهُ أَكْبَرُ", 100, Kind::Dhikr);
    add(&mut dhikrs, "لَا حَوْلَ وَلَا قُوَّةَ إِلَّا بِاللَّهِ", 100, Kind::Dhikr);
    add(&mut dhikrs, "أَسْتَغْفِرُ اللَّهَ وَأَتُوبُ إِلَيْهِ", 100, Kind::Dhikr);
    add(&mut dhikrs, "اللَّهُمَّ صَلِّ وَسَلِّمْ عَلَى نَبِيِّنَا مُحَمَّدٍ", 10, Kind::Dhikr);
    add(&mut dhikrs, "لَا إِلَهَ إِلَّا اللَّهُ وَحْدَهُ لَا شَرِيكَ لَهُ، لَهُ الْمُلْكُ وَلَهُ الْحَمْدُ وَهُوَ عَلَى كُلِّ شَيْءٍ قَدِيرٌ", 10, Kind::Dhikr);
    // --- tasbih
    let tasbih = [
        ("سُبْحَانَ اللَّهِ", 33),
        ("الْحَمْدُ لِلَّهِ", 33),
        ("اللَّهُ أَكْبَرُ", 34),
        ("لَا إِلَهَ إِلَّا اللَّهُ", 100),
        ("أَسْتَغْفِرُ اللَّهَ", 100),
        ("سُبْحَانَ اللَّهِ وَبِحَمْدِهِ", 100),
        ("سُبْحَانَ اللَّهِ الْعَظِيمِ", 100),
        ("لَا حَوْلَ وَلَا قُوَّةَ إِلَّا بِاللَّهِ", 100),
        ("اللَّهُمَّ صَلِّ عَلَى مُحَمَّدٍ", 100),
        ("حَسْبِيَ اللَّهُ وَنِعْمَ الْوَكِيلُ", 100),
        ("اللَّهُ أَكْبَرُ كَبِيرًا وَالْحَمْدُ لِلَّهِ كَثِيرًا", 33),
        ("أَسْتَغْفِرُ اللَّهَ الْعَظِيمَ وَأَتُوبُ إِلَيْهِ", 33),
    ];
    for (text, count) in tasbih {
        add(&mut dhikrs, text, count, Kind::Tasbih);
    }

    // --- routines, by the ids the adhkar were given in order
    let ids = |from: usize, to: usize| (from..=to).map(|i| format!("b-d-{i}")).collect::<Vec<_>>();
    let routines = vec![
        Routine { id: "b-r-1".into(), name: "أذكار الصباح".into(), items: ids(1, 13), builtin: true },
        Routine { id: "b-r-2".into(), name: "أذكار المساء".into(), items: ids(1, 13), builtin: true },
        Routine { id: "b-r-3".into(), name: "أذكار النوم".into(), items: vec!["b-d-1".into(), "b-d-2".into(), "b-d-3".into(), "b-d-4".into(), "b-d-13".into(), "b-d-14".into()], builtin: true },
        Routine { id: "b-r-4".into(), name: "تسبيح بعد الصلاة".into(), items: vec!["b-d-21".into(), "b-d-22".into(), "b-d-23".into()], builtin: true },
    ];
    (dhikrs, routines)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_seed_has_items_and_routines_point_at_them() {
        let (dhikrs, routines) = super::seed();
        assert!(dhikrs.len() >= 20);
        assert!(!routines.is_empty());
        for routine in &routines {
            for id in &routine.items {
                assert!(dhikrs.iter().any(|d| &d.id == id), "{id} of {}", routine.name);
            }
        }
        // the ids are unique
        let mut ids: Vec<&str> = dhikrs.iter().map(|d| d.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), dhikrs.len());
    }
}
