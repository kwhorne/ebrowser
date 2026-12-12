//! The filter lists Settings ▸ Ad blocking offers (Cra's `DesktopFilterLists.swift`), and the
//! settings rules that turn them on and off. Generated from Cra's catalog; keep its order.

use crate::settings::AppSettings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterCategory {
    Ads,
    Tracking,
    Security,
    Mixed,
    Cookies,
    Social,
    Annoyances,
    Compatibility,
    Regional,
}

#[derive(Clone, Copy, Debug)]
pub struct FilterList {
    pub name: &'static str,
    pub detail: &'static str,
    pub address: &'static str,
    pub category: FilterCategory,
}

pub const UBLOCK_FILTERS_ADDRESS: &str = "https://ublockorigin.github.io/uAssetsCDN/filters/filters.min.txt";
pub const UBLOCK_QUICK_FIXES_ADDRESS: &str = "https://ublockorigin.github.io/uAssets/filters/quick-fixes.txt";
pub const ADGUARD_BASE_ADDRESS: &str = "https://filters.adtidy.org/extension/ublock/filters/2_without_easylist.txt";
pub const WARNING_LIST_ADDRESS: &str = "https://easylist-downloads.adblockplus.org/antiadblockfilters.txt";

/// Strict ad blocking: EasyList and EasyPrivacy as page lists, beside the built-in blocker.
pub const STRICT_ADDRESSES: [&str; 2] = ["https://easylist.to/easylist/easylist.txt", "https://easylist.to/easylist/easyprivacy.txt"];
/// What strict adds for pages since strict lists version 1.
pub const STRICT_PAGE_ADDRESSES: [&str; 3] = [UBLOCK_FILTERS_ADDRESS, UBLOCK_QUICK_FIXES_ADDRESS, ADGUARD_BASE_ADDRESS];

pub const CATALOG: &[FilterList] = &[
    FilterList { name: "EasyList", detail: "Ads on international sites", address: "https://easylist.to/easylist/easylist.txt", category: FilterCategory::Ads },
    FilterList { name: "EasyPrivacy", detail: "Tracking and analytics", address: "https://easylist.to/easylist/easyprivacy.txt", category: FilterCategory::Tracking },
    FilterList { name: "EasyList Cookie List", detail: "Cookie notices", address: "https://secure.fanboy.co.nz/fanboy-cookiemonster.txt", category: FilterCategory::Cookies },
    FilterList { name: "Fanboy’s Annoyance List", detail: "Overlays, social widgets and cookie notices", address: "https://easylist-downloads.adblockplus.org/fanboy-annoyance.txt", category: FilterCategory::Annoyances },
    FilterList { name: "Fanboy’s Social Blocking List", detail: "Social sharing buttons and widgets", address: "https://easylist-downloads.adblockplus.org/fanboy-social.txt", category: FilterCategory::Social },
    FilterList { name: "AdGuard Popups", detail: "Promotional popups and overlays", address: "https://raw.githubusercontent.com/AdguardTeam/FiltersRegistry/master/filters/filter_19_Annoyances_Popups/filter.txt", category: FilterCategory::Annoyances },
    FilterList { name: "AdGuard Widgets", detail: "Third-party widgets, including support chats", address: "https://raw.githubusercontent.com/AdguardTeam/FiltersRegistry/master/filters/filter_22_Annoyances_Widgets/filter.txt", category: FilterCategory::Annoyances },
    FilterList { name: "Adblock Warning Removal List", detail: "Anti-adblock notices", address: "https://easylist-downloads.adblockplus.org/antiadblockfilters.txt", category: FilterCategory::Ads },
    FilterList { name: "StevenBlack Unified Hosts", detail: "Advertising and tracking domains", address: "https://raw.githubusercontent.com/StevenBlack/hosts/master/hosts", category: FilterCategory::Mixed },
    FilterList { name: "HaGeZi Multi NORMAL", detail: "For everyday browsing. Blocks ad, tracker, phishing and malware domains while allowing crash reports.", address: "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/wildcard/multi-onlydomains.txt", category: FilterCategory::Mixed },
    FilterList { name: "HaGeZi Multi PRO Mini", detail: "A smaller download for everyday sites, including common crash trackers. Its domains are included in full PRO.", address: "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/wildcard/pro.mini-onlydomains.txt", category: FilterCategory::Mixed },
    FilterList { name: "HaGeZi Multi PRO", detail: "Covers less common trackers as well. Choose it for maximum coverage if you can make site exceptions.", address: "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/wildcard/pro-onlydomains.txt", category: FilterCategory::Mixed },
    FilterList { name: "Arabic", detail: "Liste AR", address: "https://easylist-downloads.adblockplus.org/Liste_AR.txt", category: FilterCategory::Regional },
    FilterList { name: "Bulgarian", detail: "Bulgarian List", address: "https://stanev.org/abp/adblock_bg.txt", category: FilterCategory::Regional },
    FilterList { name: "Chinese", detail: "EasyList China", address: "https://easylist-downloads.adblockplus.org/easylistchina.txt", category: FilterCategory::Regional },
    FilterList { name: "Chinese", detail: "AdGuard Chinese", address: "https://raw.githubusercontent.com/AdguardTeam/FiltersRegistry/master/filters/filter_224_Chinese/filter.txt", category: FilterCategory::Regional },
    FilterList { name: "Czech and Slovak", detail: "EasyList Czech and Slovak", address: "https://raw.githubusercontent.com/tomasko126/easylistczechandslovak/master/filters.txt", category: FilterCategory::Regional },
    FilterList { name: "Dutch", detail: "EasyList Dutch", address: "https://easylist-downloads.adblockplus.org/easylistdutch.txt", category: FilterCategory::Regional },
    FilterList { name: "Dutch", detail: "AdGuard Dutch", address: "https://raw.githubusercontent.com/AdguardTeam/FiltersRegistry/master/filters/filter_8_Dutch/filter.txt", category: FilterCategory::Regional },
    FilterList { name: "French", detail: "Liste FR", address: "https://easylist-downloads.adblockplus.org/liste_fr.txt", category: FilterCategory::Regional },
    FilterList { name: "French", detail: "AdGuard French", address: "https://raw.githubusercontent.com/AdguardTeam/FiltersRegistry/master/filters/filter_16_French/filter.txt", category: FilterCategory::Regional },
    FilterList { name: "German", detail: "EasyList Germany", address: "https://easylist.to/easylistgermany/easylistgermany.txt", category: FilterCategory::Regional },
    FilterList { name: "German", detail: "AdGuard German", address: "https://raw.githubusercontent.com/AdguardTeam/FiltersRegistry/master/filters/filter_6_German/filter.txt", category: FilterCategory::Regional },
    FilterList { name: "Greek", detail: "void.gr", address: "https://www.void.gr/kargig/void-gr-filters.txt", category: FilterCategory::Regional },
    FilterList { name: "Hungarian", detail: "hufilter", address: "https://cdn.jsdelivr.net/gh/hufilter/hufilter@gh-pages/hufilter.txt", category: FilterCategory::Regional },
    FilterList { name: "Indian languages", detail: "IndianList", address: "https://easylist-downloads.adblockplus.org/indianlist.txt", category: FilterCategory::Regional },
    FilterList { name: "Indonesian and Malay", detail: "ABPindo", address: "https://raw.githubusercontent.com/ABPindo/indonesianadblockrules/master/subscriptions/abpindo.txt", category: FilterCategory::Regional },
    FilterList { name: "Italian", detail: "EasyList Italy", address: "https://easylist-downloads.adblockplus.org/easylistitaly.txt", category: FilterCategory::Regional },
    FilterList { name: "Italian", detail: "AdGuard Italian", address: "https://raw.githubusercontent.com/AdguardTeam/FiltersRegistry/master/filters/filter_26_Italian/filter.txt", category: FilterCategory::Regional },
    FilterList { name: "Japanese", detail: "Japanese Filters", address: "https://easylist-downloads.adblockplus.org/japanese-filters.txt", category: FilterCategory::Regional },
    FilterList { name: "Japanese", detail: "AdGuard Japanese", address: "https://raw.githubusercontent.com/AdguardTeam/FiltersRegistry/master/filters/filter_7_Japanese/filter.txt", category: FilterCategory::Regional },
    FilterList { name: "Korean", detail: "YousList", address: "https://raw.githubusercontent.com/yous/YousList/master/youslist.txt", category: FilterCategory::Regional },
    FilterList { name: "Lithuanian", detail: "EasyList Lithuania", address: "https://raw.githubusercontent.com/EasyList-Lithuania/easylist_lithuania/master/easylistlithuania.txt", category: FilterCategory::Regional },
    FilterList { name: "Nordic countries", detail: "Dandelion Sprout’s Nordic Filters", address: "https://raw.githubusercontent.com/DandelionSprout/adfilt/master/NorwegianExperimentalList%20alternate%20versions/NordicFiltersABP-Inclusion.txt", category: FilterCategory::Regional },
    FilterList { name: "Persian", detail: "AdBlockFarsi", address: "https://raw.githubusercontent.com/SlashArash/adblockfa/master/adblockfa.txt", category: FilterCategory::Regional },
    FilterList { name: "Polish", detail: "EasyList Polish", address: "https://easylist-downloads.adblockplus.org/easylistpolish.txt", category: FilterCategory::Regional },
    FilterList { name: "Polish", detail: "AdGuard Polish", address: "https://raw.githubusercontent.com/AdguardTeam/FiltersRegistry/master/filters/filter_27_Polish/filter.txt", category: FilterCategory::Regional },
    FilterList { name: "Portuguese", detail: "EasyList Portuguese", address: "https://easylist-downloads.adblockplus.org/easylistportuguese.txt", category: FilterCategory::Regional },
    FilterList { name: "Russian", detail: "AdGuard Russian", address: "https://raw.githubusercontent.com/AdguardTeam/FiltersRegistry/master/filters/filter_1_Russian/filter.txt", category: FilterCategory::Regional },
    FilterList { name: "Spanish", detail: "EasyList Spanish", address: "https://easylist-downloads.adblockplus.org/easylistspanish.txt", category: FilterCategory::Regional },
    FilterList { name: "Spanish and Portuguese", detail: "AdGuard Spanish/Portuguese", address: "https://raw.githubusercontent.com/AdguardTeam/FiltersRegistry/master/filters/filter_9_Spanish/filter.txt", category: FilterCategory::Regional },
    FilterList { name: "Turkish", detail: "Turkish Filters", address: "https://easylist-downloads.adblockplus.org/turkish-filters.txt", category: FilterCategory::Regional },
    FilterList { name: "Turkish", detail: "AdGuard Turkish", address: "https://raw.githubusercontent.com/AdguardTeam/FiltersRegistry/master/filters/filter_13_Turkish/filter.txt", category: FilterCategory::Regional },
    FilterList { name: "Ukrainian", detail: "AdGuard Ukrainian", address: "https://raw.githubusercontent.com/AdguardTeam/FiltersRegistry/master/filters/filter_23_Ukrainian/filter.txt", category: FilterCategory::Regional },
    FilterList { name: "Vietnamese", detail: "ABPVN", address: "https://raw.githubusercontent.com/abpvn/abpvn/master/filter/abpvn.txt", category: FilterCategory::Regional },
    FilterList { name: "uBlock filters – Ads", detail: "Ad requests and page elements, alongside EasyList", address: "https://ublockorigin.github.io/uAssetsCDN/filters/filters.min.txt", category: FilterCategory::Ads },
    FilterList { name: "uBlock filters – Badware risks", detail: "Requests to known harmful resources", address: "https://ublockorigin.github.io/uAssets/filters/badware.txt", category: FilterCategory::Security },
    FilterList { name: "uBlock filters – Privacy", detail: "Tracking requests and page elements", address: "https://ublockorigin.github.io/uAssetsCDN/filters/privacy.min.txt", category: FilterCategory::Tracking },
    FilterList { name: "uBlock filters – Unbreak", detail: "Exceptions that restore site functionality", address: "https://ublockorigin.github.io/uAssets/filters/unbreak.txt", category: FilterCategory::Compatibility },
    FilterList { name: "uBlock filters – Quick fixes", detail: "Time-sensitive fixes for broken pages", address: "https://ublockorigin.github.io/uAssets/filters/quick-fixes.txt", category: FilterCategory::Compatibility },
    FilterList { name: "uBlock filters – Experimental", detail: "Experimental rules that may affect site behaviour", address: "https://ublockorigin.github.io/uAssets/filters/experimental.txt", category: FilterCategory::Compatibility },
    FilterList { name: "AdGuard – Ads", detail: "Advertising requests and page elements", address: "https://filters.adtidy.org/extension/ublock/filters/2_without_easylist.txt", category: FilterCategory::Ads },
    FilterList { name: "AdGuard – Mobile Ads", detail: "Advertising on mobile sites", address: "https://filters.adtidy.org/extension/ublock/filters/11.txt", category: FilterCategory::Ads },
    FilterList { name: "AdGuard – Cookie Notices", detail: "Cookie banners and consent overlays", address: "https://filters.adtidy.org/extension/ublock/filters/18.txt", category: FilterCategory::Cookies },
    FilterList { name: "uBlock filters – Cookie Notices", detail: "Companion rules for EasyList and AdGuard cookie lists", address: "https://ublockorigin.github.io/uAssets/filters/annoyances-cookies.txt", category: FilterCategory::Cookies },
    FilterList { name: "AdGuard – Social Widgets", detail: "Social sharing buttons and embedded widgets", address: "https://filters.adtidy.org/extension/ublock/filters/4.txt", category: FilterCategory::Social },
    FilterList { name: "Fanboy – Anti-Facebook", detail: "Third-party Facebook widgets and connections", address: "https://secure.fanboy.co.nz/fanboy-antifacebook.txt", category: FilterCategory::Social },
    FilterList { name: "AdGuard – Mobile App Banners", detail: "Prompts to install mobile apps", address: "https://filters.adtidy.org/extension/ublock/filters/20.txt", category: FilterCategory::Annoyances },
    FilterList { name: "AdGuard – Other Annoyances", detail: "Promotional notices and other distractions", address: "https://filters.adtidy.org/extension/ublock/filters/21.txt", category: FilterCategory::Annoyances },
    FilterList { name: "EasyList – Other Annoyances", detail: "Page overlays and other distractions", address: "https://ublockorigin.github.io/uAssets/thirdparties/easylist-annoyances.txt", category: FilterCategory::Annoyances },
    FilterList { name: "EasyList – Chat Widgets", detail: "Embedded chat and support widgets", address: "https://ublockorigin.github.io/uAssets/thirdparties/easylist-chat.txt", category: FilterCategory::Annoyances },
    FilterList { name: "EasyList – AI Widgets", detail: "AI assistant widgets on websites", address: "https://ublockorigin.github.io/uAssets/thirdparties/easylist-ai.txt", category: FilterCategory::Annoyances },
    FilterList { name: "EasyList – Newsletter Notices", detail: "Newsletter signup prompts", address: "https://ublockorigin.github.io/uAssets/thirdparties/easylist-newsletters.txt", category: FilterCategory::Annoyances },
    FilterList { name: "EasyList – Notifications", detail: "Prompts to enable browser notifications", address: "https://ublockorigin.github.io/uAssets/thirdparties/easylist-notifications.txt", category: FilterCategory::Annoyances },
    FilterList { name: "uBlock filters – Annoyances", detail: "Additional rules for overlays and intrusive widgets", address: "https://ublockorigin.github.io/uAssetsCDN/filters/annoyances.min.txt", category: FilterCategory::Annoyances },
    FilterList { name: "Albanian", detail: "Adblock List for Albania", address: "https://raw.githubusercontent.com/AnXh3L0/blocklist/master/albanian-easylist-addition/Albania.txt", category: FilterCategory::Regional },
    FilterList { name: "Estonian", detail: "Eesti saitidele kohandatud filter", address: "https://ubo-et.lepik.io/list.txt", category: FilterCategory::Regional },
    FilterList { name: "Finnish", detail: "Adblock List for Finland", address: "https://raw.githubusercontent.com/finnish-easylist-addition/finnish-easylist-addition/gh-pages/Finland_adb.txt", category: FilterCategory::Regional },
    FilterList { name: "Persian", detail: "PersianBlocker · Hosts edition", address: "https://raw.githubusercontent.com/MasterKia/PersianBlocker/main/PersianBlockerHosts.txt", category: FilterCategory::Regional },
    FilterList { name: "Hebrew", detail: "EasyList Hebrew", address: "https://raw.githubusercontent.com/easylist/EasyListHebrew/master/EasyListHebrew.txt", category: FilterCategory::Regional },
    FilterList { name: "Korean", detail: "List-KR · Domain rules", address: "https://cdn.jsdelivr.net/npm/@list-kr/filterslists@latest/dist/filterslist-DNS.txt", category: FilterCategory::Regional },
    FilterList { name: "Latvian", detail: "Latvian List", address: "https://raw.githubusercontent.com/Latvian-List/adblock-latvian/master/lists/latvian-list.txt", category: FilterCategory::Regional },
    FilterList { name: "Macedonian", detail: "Macedonian adBlock Filters", address: "https://raw.githubusercontent.com/DeepSpaceHarbor/Macedonian-adBlock-Filters/master/Filters", category: FilterCategory::Regional },
    FilterList { name: "Romanian", detail: "Romanian Ad (ROad) Block List Light", address: "https://raw.githubusercontent.com/tcptomato/ROad-Block/master/road-block-filters-light.txt", category: FilterCategory::Regional },
    FilterList { name: "Russian", detail: "RU AdList: Counters", address: "https://raw.githubusercontent.com/easylist/ruadlist/master/cntblock.txt", category: FilterCategory::Regional },
    FilterList { name: "Slovenian", detail: "Slovenian List", address: "https://raw.githubusercontent.com/betterwebleon/slovenian-list/master/filters.txt", category: FilterCategory::Regional },
    FilterList { name: "Swedish", detail: "Frellwit's Swedish Filter", address: "https://raw.githubusercontent.com/lassekongo83/Frellwits-filter-lists/master/Frellwits-Swedish-Filter.txt", category: FilterCategory::Regional },
    FilterList { name: "Thai", detail: "EasyList Thailand", address: "https://raw.githubusercontent.com/easylist-thailand/easylist-thailand/master/subscription/easylist-thailand.txt", category: FilterCategory::Regional },
];

pub fn in_catalog(address: &str) -> bool {
    CATALOG.iter().any(|l| l.address == address)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdBlockingLevel {
    Standard,
    Strict,
}

impl AppSettings {
    pub fn ad_blocking_level(&self) -> AdBlockingLevel {
        if STRICT_ADDRESSES.iter().all(|a| self.custom_blocklists.iter().any(|c| c == a)) {
            AdBlockingLevel::Strict
        } else {
            AdBlockingLevel::Standard
        }
    }

    pub fn set_ad_blocking_level(&mut self, level: AdBlockingLevel) {
        for address in STRICT_ADDRESSES.iter().chain(STRICT_PAGE_ADDRESSES.iter()) {
            self.set_filter_list(address, level == AdBlockingLevel::Strict);
        }
    }

    /// Strict from before version 1 gets the page lists strict has had since.
    pub fn upgrade_strict_lists(&mut self) {
        if self.strict_lists_version >= 1 {
            return;
        }
        self.strict_lists_version = 1;
        if self.ad_blocking_level() != AdBlockingLevel::Strict {
            return;
        }
        for address in STRICT_PAGE_ADDRESSES {
            if !self.custom_blocklists.iter().any(|c| c == address) {
                self.custom_blocklists.push(address.to_string());
            }
        }
    }

    /// A list on or off. A list of one's own that is off is remembered, so it can come back.
    pub fn set_filter_list(&mut self, address: &str, enabled: bool) {
        self.disabled_custom_blocklists.retain(|a| a != address);
        if enabled {
            if !self.custom_blocklists.iter().any(|a| a == address) {
                self.custom_blocklists.push(address.to_string());
            }
        } else {
            self.custom_blocklists.retain(|a| a != address);
            if !in_catalog(address) {
                self.disabled_custom_blocklists.push(address.to_string());
            }
        }
    }

    pub fn forget_filter_list(&mut self, address: &str) {
        self.custom_blocklists.retain(|a| a != address);
        self.disabled_custom_blocklists.retain(|a| a != address);
    }

    pub fn removes_adblock_warnings(&self) -> bool {
        self.custom_blocklists.iter().any(|a| a == WARNING_LIST_ADDRESS)
            && !self.disabled_custom_blocklists.iter().any(|a| a == WARNING_LIST_ADDRESS)
    }

    /// Lists of one's own, on or off, sorted.
    pub fn custom_filter_addresses(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .custom_blocklists
            .iter()
            .chain(self.disabled_custom_blocklists.iter())
            .filter(|a| !in_catalog(a))
            .cloned()
            .collect();
        out.sort();
        out.dedup();
        out
    }
}
