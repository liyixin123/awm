use awm_core::{DateRange, Month, TaskFilter, TaskSource, TaskStatus, TaskSummary};
use chrono::NaiveDate;

fn sample_task() -> TaskSummary {
    TaskSummary {
        id: "TASK-20260228-120000-a12345fedcba".into(),
        title: "Café launch".into(),
        date: "2026-02-28".into(),
        created_at: None,
        updated_at: None,
        status: TaskStatus::Completed,
        source: TaskSource::Linked,
        workflow_type: Some("Release Report".into()),
        workflow_record_id: Some("TASK-20260228-120000-a12345fedcba".into()),
        workflow_reference: None,
        summary: Some("Measurements are ready".into()),
        tags: Vec::new(),
        trace_dir: None,
        workflow_dir: None,
        final_count: 1,
        raw_bytes: 100,
        tmp_bytes: 4,
        final_bytes: 1,
        warnings: Vec::new(),
    }
}

#[test]
fn filters_by_task_date_and_source_together() {
    let task = sample_task();
    let mut filter = TaskFilter {
        month: Some("2026-02".parse().unwrap()),
        source: Some(TaskSource::Linked),
        ..TaskFilter::default()
    };
    assert!(filter.matches(&task));

    filter.source = Some(TaskSource::Workflow);
    assert!(!filter.matches(&task));
    filter.source = None;
    filter.month = Some("2026-03".parse().unwrap());
    assert!(!filter.matches(&task));
}

#[test]
fn accepts_any_selected_canonical_status() {
    let mut task = sample_task();
    let mut filter = TaskFilter {
        statuses: vec![TaskStatus::InProgress, TaskStatus::Unknown(String::new())],
        ..TaskFilter::default()
    };
    assert!(!filter.matches(&task));
    task.status = TaskStatus::InProgress;
    assert!(filter.matches(&task));
    task.status = TaskStatus::Unknown("custom workflow state".into());
    assert!(filter.matches(&task));
    filter.statuses.clear();
    assert!(filter.matches(&task));
}

#[test]
fn searches_title_summary_workflow_type_and_workflow_record_id() {
    let task = sample_task();
    let mut filter = TaskFilter::default();
    for query in ["CAFÉ", "Ready", "rELEASE", "a12345FEDCBA"] {
        filter.query = Some(query.into());
        assert!(filter.matches(&task), "{query}");
    }
    filter.query = Some("missing".into());
    assert!(!filter.matches(&task));
}

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

fn task_with_date(value: &str) -> TaskSummary {
    let mut task = sample_task();
    task.date = value.into();
    task
}

#[test]
fn date_range_includes_boundary_dates_and_excludes_neighbors() {
    let filter = TaskFilter {
        date_range: Some(DateRange::inclusive(date(2026, 10, 28), date(2026, 11, 4))),
        ..TaskFilter::default()
    };

    for included in ["2026-10-28", "2026-10-31", "2026-11-01", "2026-11-04"] {
        assert!(filter.matches(&task_with_date(included)), "{included}");
    }
    for excluded in ["2026-10-27", "2026-11-05"] {
        assert!(!filter.matches(&task_with_date(excluded)), "{excluded}");
    }
}

#[test]
fn date_range_supports_cross_year_reverse_order_and_same_day_selection() {
    let cross_year = DateRange::inclusive(date(2026, 1, 3), date(2025, 12, 29));
    assert_eq!(cross_year.start(), date(2025, 12, 29));
    assert_eq!(cross_year.end(), date(2026, 1, 3));
    assert_eq!(cross_year.to_string(), "2025-12-29 \u{2013} 2026-01-03");

    let filter = TaskFilter {
        date_range: Some(cross_year),
        ..TaskFilter::default()
    };
    for included in ["2025-12-29", "2025-12-31", "2026-01-01", "2026-01-03"] {
        assert!(filter.matches(&task_with_date(included)), "{included}");
    }
    for excluded in ["2025-12-28", "2026-01-04"] {
        assert!(!filter.matches(&task_with_date(excluded)), "{excluded}");
    }

    let same_day = DateRange::inclusive(date(2026, 2, 28), date(2026, 2, 28));
    assert_eq!(same_day.to_string(), "2026-02-28 \u{2013} 2026-02-28");
    let same_day_filter = TaskFilter {
        date_range: Some(same_day),
        ..TaskFilter::default()
    };
    assert!(same_day_filter.matches(&task_with_date("2026-02-28")));
    assert!(!same_day_filter.matches(&task_with_date("2026-02-27")));
    assert!(!same_day_filter.matches(&task_with_date("2026-03-01")));
}

#[test]
fn date_range_rejects_malformed_and_invalid_task_dates() {
    let filter = TaskFilter {
        date_range: Some(DateRange::inclusive(date(2026, 2, 1), date(2026, 3, 5))),
        ..TaskFilter::default()
    };
    for invalid in [
        "",
        "2026-2-28",
        "2026-02-28T12:00:00Z",
        "+2026-02-28",
        "2026-02-29",
        "2026-02-30",
        "not-a-date",
    ] {
        assert!(!filter.matches(&task_with_date(invalid)), "{invalid}");
    }
}

#[test]
fn date_range_matches_task_date_even_when_timestamps_differ() {
    let mut task = task_with_date("2026-02-28");
    task.created_at = Some("2026-03-10T09:00:00Z".into());
    task.updated_at = Some("2026-03-12T18:30:00Z".into());

    let feb_filter = TaskFilter {
        date_range: Some(DateRange::inclusive(date(2026, 2, 27), date(2026, 2, 28))),
        ..TaskFilter::default()
    };
    assert!(feb_filter.matches(&task));

    let mar_filter = TaskFilter {
        date_range: Some(DateRange::inclusive(date(2026, 3, 1), date(2026, 3, 15))),
        ..TaskFilter::default()
    };
    assert!(!mar_filter.matches(&task));
}

#[test]
fn date_range_composes_with_status_source_query_and_tmp_filters() {
    let base = sample_task();
    let filter = TaskFilter {
        date_range: Some(DateRange::inclusive(date(2026, 2, 20), date(2026, 3, 2))),
        statuses: vec![TaskStatus::Completed],
        source: Some(TaskSource::Linked),
        query: Some("launch".into()),
        has_tmp: true,
        ..TaskFilter::default()
    };
    assert!(filter.matches(&base));

    let mut wrong_date = base.clone();
    wrong_date.date = "2026-03-03".into();
    assert!(!filter.matches(&wrong_date));

    let mut wrong_status = base.clone();
    wrong_status.status = TaskStatus::Pending;
    assert!(!filter.matches(&wrong_status));

    let mut wrong_source = base.clone();
    wrong_source.source = TaskSource::Trace;
    assert!(!filter.matches(&wrong_source));

    let mut wrong_title = base.clone();
    wrong_title.title = "Other task".into();
    assert!(!filter.matches(&wrong_title));

    let mut no_tmp = base;
    no_tmp.tmp_bytes = 0;
    assert!(!filter.matches(&no_tmp));
}

#[test]
fn month_filter_regression_matches_exact_month_and_rejects_invalid_dates() {
    let filter = TaskFilter {
        month: Some("2026-02".parse::<Month>().unwrap()),
        ..TaskFilter::default()
    };
    assert!(filter.matches(&task_with_date("2026-02-01")));
    assert!(filter.matches(&task_with_date("2026-02-28")));
    for excluded in [
        "2026-01-31",
        "2026-03-01",
        "2026-02-29",
        "+2026-02-01",
        "2026-02-01T00:00:00Z",
    ] {
        assert!(!filter.matches(&task_with_date(excluded)), "{excluded}");
    }
}
