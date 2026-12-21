//! Радар Синергії в Каталозі (#21):
//! локальний кураторський індекс популярних екосистем + живий пошук аддонів через Modrinth API.

use std::collections::HashSet;

use exm_core::model::{ContentPlatform, ContentQuery, ContentType, LoaderKind};
pub use exm_core::model::{SynergyKind, SynergyQuery, SynergySuggestion};

use crate::modrinth::ModrinthClient;

struct CuratedEntry {
    match_keys: &'static [&'static str],
    items: &'static [(&'static str, &'static str, &'static str, SynergyKind)],
}

const CURATED_ECOSYSTEMS: &[CuratedEntry] = &[
    CuratedEntry {
        match_keys: &["create"],
        items: &[
            (
                "create-steam-n-rails",
                "Create: Steam 'n' Rails",
                "Розширює поїзди, колії та декоративні деталі Create.",
                SynergyKind::Addon,
            ),
            (
                "create-crafts-and-additions",
                "Create Crafts & Additions",
                "Додає генератори та сумісність Create з електрикою FE.",
                SynergyKind::Addon,
            ),
            (
                "create-enchantment-industry",
                "Create: Enchantment Industry",
                "Автоматизація досвіду та зачарувань у стилі Create.",
                SynergyKind::Addon,
            ),
            (
                "slice-and-dice",
                "Create: Slice & Dice",
                "Інтеграція механізмів Create із Farmer's Delight.",
                SynergyKind::CompatibilityFix,
            ),
            (
                "jei",
                "Just Enough Items (JEI)",
                "Зручний перегляд усіх рецептів Create прямо в грі.",
                SynergyKind::RecommendedPair,
            ),
        ],
    },
    CuratedEntry {
        match_keys: &["ae2", "applied-energistics-2", "appliedenergistics2"],
        items: &[
            (
                "extendedae",
                "ExtendedAE",
                "Розширені інтерфейси, автокрафт і прискорений імпорт ME-мережі.",
                SynergyKind::Addon,
            ),
            (
                "mega-cells",
                "MEGA Cells",
                "Високоємні комірки пам'яті для великих баз AE2.",
                SynergyKind::Addon,
            ),
            (
                "applied-mekanistics",
                "Applied Mekanistics",
                "Безшовна робота газів і ресурсів Mekanism у мережі AE2.",
                SynergyKind::CompatibilityFix,
            ),
            (
                "jade",
                "Jade",
                "Показує стан каналів, енергії та автокрафту при наведенні.",
                SynergyKind::RecommendedPair,
            ),
        ],
    },
    CuratedEntry {
        match_keys: &["botania"],
        items: &[
            (
                "patchouli",
                "Patchouli",
                "Обов'язкова книга-гайд Lexica Botania.",
                SynergyKind::Dependency,
            ),
            (
                "mythicbotany",
                "MythicBotany",
                "Новий контент, руни та предмети для пізньої гри Botania.",
                SynergyKind::Addon,
            ),
        ],
    },
    CuratedEntry {
        match_keys: &["mekanism"],
        items: &[
            (
                "mekanism-generators",
                "Mekanism Generators",
                "Реактори, турбіни й сонячні панелі для енергії Mekanism.",
                SynergyKind::Addon,
            ),
            (
                "mekanism-tools",
                "Mekanism Tools",
                "Броня та інструменти зі сплавів Mekanism.",
                SynergyKind::Addon,
            ),
            (
                "applied-mekanistics",
                "Applied Mekanistics",
                "Зручне зберігання газів Mekanism у ME-мережі.",
                SynergyKind::CompatibilityFix,
            ),
        ],
    },
    CuratedEntry {
        match_keys: &["sodium", "embeddium"],
        items: &[
            (
                "lithium",
                "Lithium",
                "Оптимізація серверної фізики та AI без зміни механік.",
                SynergyKind::RecommendedPair,
            ),
            (
                "immediatelyfast",
                "ImmediatelyFast",
                "Прискорює рендер інтерфейсів, шрифтів і мобів.",
                SynergyKind::RecommendedPair,
            ),
            (
                "sodium-extra",
                "Sodium Extra",
                "Тонке налаштування частинок, анімацій і FPS.",
                SynergyKind::Addon,
            ),
            (
                "iris",
                "Iris Shaders",
                "Підтримка шейдерпаків із максимальною продуктивністю.",
                SynergyKind::RecommendedPair,
            ),
        ],
    },
    CuratedEntry {
        match_keys: &["iris", "oculus"],
        items: &[
            (
                "sodium",
                "Sodium",
                "Базовий високошвидкісний рендерер для шейдерів.",
                SynergyKind::Dependency,
            ),
            (
                "entityculling",
                "Entity Culling",
                "Прибирає зайве навантаження від невидимих мобів при шейдерах.",
                SynergyKind::RecommendedPair,
            ),
        ],
    },
    CuratedEntry {
        match_keys: &["farmers-delight", "farmersdelight"],
        items: &[
            (
                "nethers-delight",
                "Nether's Delight",
                "Кулінарія та нові страви з ресурсів Незеру.",
                SynergyKind::Addon,
            ),
            (
                "oceans-delight",
                "Ocean's Delight",
                "Морські рецепти та страви у стилі Farmer's Delight.",
                SynergyKind::Addon,
            ),
            (
                "slice-and-dice",
                "Create: Slice & Dice",
                "Автоматизація кухонних рецептів через Create.",
                SynergyKind::CompatibilityFix,
            ),
        ],
    },
];

fn normalize_key(value: &str) -> String {
    value
        .trim()
        .to_ascii_lowercase()
        .replace('_', "-")
        .replace(' ', "-")
}

/// Швидкий локальний пошук синергій у кураторському індексі (працює миттєво й офлайн).
pub fn curated_synergies_for(slug: &str, title: &str) -> Vec<SynergySuggestion> {
    let norm_slug = normalize_key(slug);
    let norm_title = normalize_key(title);
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    for eco in CURATED_ECOSYSTEMS {
        let matched = eco.match_keys.iter().any(|&k| {
            norm_slug == k
                || norm_title == k
                || (k.len() >= 4 && (norm_slug.starts_with(k) || norm_title.contains(k)))
        });
        if !matched {
            continue;
        }
        for &(item_slug, item_title, reason, kind) in eco.items {
            if item_slug == norm_slug || !seen.insert(item_slug.to_owned()) {
                continue;
            }
            out.push(SynergySuggestion {
                slug: item_slug.to_owned(),
                title: item_title.to_owned(),
                reason: reason.to_owned(),
                kind,
                platform: ContentPlatform::Modrinth,
                project_id: None,
                icon_url: None,
            });
        }
    }

    out
}

/// Комбінує локальний кураторський індекс із живим пошуком аддонів через Modrinth API.
/// При офлайні або помилці мережі м'яко повертає кураторський список.
pub async fn find_synergies(
    http: &reqwest::Client,
    slug: &str,
    title: &str,
    game_version: Option<&str>,
    loader: Option<LoaderKind>,
    limit: usize,
) -> Vec<SynergySuggestion> {
    let mut out = curated_synergies_for(slug, title);
    let mut seen: HashSet<String> = out.iter().map(|s| normalize_key(&s.slug)).collect();
    seen.insert(normalize_key(slug));

    if out.len() >= limit {
        out.truncate(limit);
        return out;
    }

    let mr = ModrinthClient::new(http.clone());
    let query = ContentQuery {
        platform: ContentPlatform::Modrinth,
        text: format!("{} addon", title.trim()),
        content_type: ContentType::Mod,
        game_version: game_version.map(str::to_owned),
        loader,
        limit: 8,
        offset: 0,
    };

    if let Ok((hits, _)) = mr.search(&query).await {
        for hit in hits {
            if out.len() >= limit {
                break;
            }
            let key = normalize_key(&hit.slug);
            if !seen.insert(key) {
                continue;
            }
            out.push(SynergySuggestion {
                slug: hit.slug,
                title: hit.title,
                reason: hit.summary,
                kind: SynergyKind::Addon,
                platform: hit.platform,
                project_id: Some(hit.project_id),
                icon_url: hit.icon_url,
            });
        }
    }

    out.truncate(limit);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curated_synergy_matches_create_and_deduplicates() {
        let items = curated_synergies_for("create", "Create");
        assert!(items.len() >= 4);
        assert!(items.iter().any(|i| i.slug == "create-steam-n-rails"));
        assert!(items.iter().any(|i| i.slug == "jei"));
        assert!(!items.iter().any(|i| i.slug == "create"));

        let unique: HashSet<_> = items.iter().map(|i| i.slug.as_str()).collect();
        assert_eq!(unique.len(), items.len());
    }

    #[test]
    fn curated_synergy_matches_sodium_and_ae2() {
        let sodium = curated_synergies_for("sodium", "Sodium");
        assert!(sodium.iter().any(|i| i.slug == "lithium"));
        assert!(sodium.iter().any(|i| i.slug == "iris"));

        let ae2 = curated_synergies_for("ae2", "Applied Energistics 2");
        assert!(ae2.iter().any(|i| i.slug == "extendedae"));
        assert!(ae2.iter().any(|i| i.slug == "mega-cells"));

        let unknown = curated_synergies_for("totally-unknown-mod", "Unknown Mod");
        assert!(unknown.is_empty());
    }
}
