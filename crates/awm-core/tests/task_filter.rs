use awm_core::{TaskFilter, TaskSource, TaskStatus, TaskSummary};

fn task() -> TaskSummary {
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
    let task = task();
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
    let mut task = task();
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
    let task = task();
    let mut filter = TaskFilter::default();
    for query in ["CAFÉ", "Ready", "rELEASE", "a12345FEDCBA"] {
        filter.query = Some(query.into());
        assert!(filter.matches(&task), "{query}");
    }
    filter.query = Some("missing".into());
    assert!(!filter.matches(&task));
}
